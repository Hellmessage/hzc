---
name: optimizer-invariants
description: 改 pack.rs 编码逻辑时的安全不变量 + optimal parser 环形窗口约束
type: project
---

改压缩器(pack.rs / bitstream / crc32)时的回归判据与隐性约束:

- **bit-identity 不变量**:凡是不改变编码决策的优化(match_length 加速、DP 内存重构、CRC 加速),压缩输出必须与旧版**逐字节一致**。验证手段:`git stash` 编译旧版二进制,对同一批输入 `cmp` 压缩产物。这是最强回归判据,比 roundtrip 更严。

- **optimal parser 环形窗口**:DP 的 `f`/`r0_at` 用 `win = MAX_MATCH+1`(4097)的环形缓冲,因为转移最远只跳 `MAX_MATCH`(4096)。**前提是任何匹配长度 ≤ MAX_MATCH**(`max_len = MAX_MATCH.min(...)` 封顶,RAW_LEN_BOUNDARIES 里的 8191 等被 `> max_raw` 过滤掉)。若将来放宽 MAX_MATCH 或改变长度上界,**必须同步调大 win**,否则环形缓冲会别名错位、静默产出错误流。`pick` 仍是全长 O(n)(回溯需要),不能也改成环形。

- **match_length** 用 8 字节一组比较,依赖 `src` 只读;重叠匹配(offs<len)也正确,因为比的是原始输入而非重建数据。

- **三 parser 运行时可选**:`pack_with(.., Parser, ..)` / `safe_pack_with` / `safe_pack_to_vec_with` 接受 `Parser::{Optimal,Lazy,Greedy}`;`pack()` 等老 API = 用 `Parser::default()`(由 feature 决定,默认 Optimal)。greedy+lazy 始终编译,optimal 仅在 `alloc` 下编译;`legacy-greedy`/`lazy-parsing` 两个 feature 现在**只决定 default、不再互斥**(no_std 无 alloc 时它们是选 parser 的唯一手段)。CLI 全局 flag `--fast`→Lazy、`--fastest`→Greedy,任意位置可加。三者共用同一比特流,任意 parser 产物都能被同一个 depack 解。
