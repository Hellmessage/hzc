# hzc

[![license](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue.svg)](#许可)

**hzc** 是 [aPLib](http://www.ibsensoftware.com/) 压缩格式的 Rust 重新实现:一个用纯 safe Rust(`#![forbid(unsafe_code)]`)从头复刻 aPLib 比特流的 LZ77 系压缩库,外加一个支持**加密 + 多文件归档**的命令行工具。

> aPLib 是 Joergen Ibsen 的小体积 LZ77 系压缩器。原始 aPLib © 1998–2014 Joergen Ibsen(www.ibsensoftware.com)。本仓库为独立重写,非原始 C 代码。

## 特性

- **纯 safe Rust** — 全仓 `forbid(unsafe_code)`,核心库可 `no_std`。
- **三档压缩速度/比率** —— 共用同一比特流,任意 parser 的产物都能被同一个 depack 解开:
  | 档位 | parser | CLI flag | 说明 |
  | --- | --- | --- | --- |
  | 默认 | optimal | (无) | 最佳压缩比,大文件较慢、吃内存 |
  | 快 | lazy | `--fast` / `-f` | 快很多,比率约差 1%,流式低内存 |
  | 最快 | greedy | `--fastest` / `-ff` | 最快,比率约差 2%,流式低内存 |
- **加密多文件归档**(`HZC1` 格式) —— Argon2id 口令派生 + XChaCha20-Poly1305 AEAD,目录递归打包,自动跳过 `.DS_Store` / `.git` / `Thumbs.db` 等垃圾。
- **完整性校验** —— 单文件流自带 `AP32` 头 + CRC32;归档解密时 AEAD tag 自动验证防篡改/防错口令。
- **跨平台发布** —— macOS / Linux / Windows(MSVC)的 arm64 与 amd64,一键交叉编译。

## 安装 / 构建

需要 Rust 1.65+(edition 2021)。统一入口是 Makefile:

```bash
make build        # 为当前主机出 release 产物 → build/bin/
make help         # 查看全部 target
```

直接用 cargo 也行:

```bash
cargo build --release -p hzc      # 产物在 build/release/hzc
```

### 交叉编译发布

```bash
make release-all                          # 全部支持的 triple
make release-aarch64-apple-darwin         # 单个 triple
```

产物命名为 `build/bin/hzc-<platform>-<arch>-<version>[.exe]`。支持的目标:

| Triple | 额外前置 |
| --- | --- |
| `aarch64-apple-darwin` | 无 |
| `x86_64-unknown-linux-gnu` | `zig` + `cargo-zigbuild` |
| `aarch64-unknown-linux-gnu` | `zig` + `cargo-zigbuild` |
| `x86_64-pc-windows-msvc` | macOS/Linux 上交叉需 `cargo-xwin`(+ LLVM/clang);Windows 本机用 VS Build Tools |
| `aarch64-pc-windows-msvc` | 同上 |

## 用法

### 加密多文件归档

```bash
# 压缩 + 加密(可多个 -c,支持文件或目录)
hzc -p <密码> -c <源文件> [-c <更多文件/目录>...] -o <输出归档>

# 解密 + 解压(输出到目录)
hzc -p <密码> -d <归档文件> -o <输出目录>
```

示例:

```bash
hzc -p hunter2 -c ./src -c notes.txt -o backup.hzc
hzc -p hunter2 -d backup.hzc -o ./restored
```

### 单文件压缩(无加密)

```bash
hzc c <文件>     <压缩输出>     # 压缩
hzc d <压缩文件> <解压输出>     # 解压
```

### 速度档

`--fast` / `-f`(lazy)与 `--fastest` / `-ff`(greedy)为全局 flag,可加在**任意位置**,两种 CLI 模式都生效;不加则为默认 optimal:

```bash
hzc --fast -p hunter2 -c bigdir -o out.hzc
hzc c big.bin big.ap --fastest
```

完整选项:`-p/--password`、`-c/--compress`、`-d/--decompress`、`-o/--output`、`-h/--help`。

## 归档格式(HZC1)

```
[ 48 字节头 ]
  0..4    magic  "HZC1"
  4       version (1)
  5       flags   (bit0 = 加密)
  6..22   salt    (16 字节, Argon2id)
  22..46  nonce   (24 字节, XChaCha20)
  46..48  保留
[ 密文 ]  XChaCha20-Poly1305(payload) || tag
```

明文 payload 内部为:`u32 文件数` + 每文件 `[u16 路径长][路径 UTF-8][u32 原始大小][u32 压缩后大小][aPLib 压缩数据]`。每个文件先用 aPLib 独立压缩(带 `AP32` 头),整体再加密。

**加密参数**:Argon2id(memory 64 MiB,iterations 3,parallelism 1,32 字节 key)派生密钥,XChaCha20-Poly1305 做 AEAD。salt 与 nonce 每次归档随机生成。

## 作为库使用

工作区含两个 crate:

- **`hzc-core`** —— 纯压缩库(`no_std` 可选),不含加密/归档/CLI。
- **`hzc`** —— CLI 二进制,在 core 之上加密码学与多文件归档。

`hzc-core` 常用 API:

```rust
// 一次性 API(需要 alloc)
let packed   = hzc_core::safe_pack_to_vec(data)?;          // AP32 头 + CRC
let restored = hzc_core::safe_depack_to_vec(&packed)?;

// 指定 parser
use hzc_core::Parser;
let packed = hzc_core::safe_pack_to_vec_with(data, Parser::Lazy)?;
```

`hzc-core` feature:

| feature | 默认 | 作用 |
| --- | --- | --- |
| `std` | ✓ | 标准库(隐含 `alloc`) |
| `alloc` | ✓(经 std) | 启用 `*_to_vec` 与 optimal parser |
| `lazy-parsing` | | 默认 parser 改为 v1 lazy |
| `legacy-greedy` | | 默认 parser 改为 v0 greedy |

> optimal parser 需要 `alloc`;greedy / lazy 始终编译。`no_std` 无 alloc 时,用 `lazy-parsing` / `legacy-greedy` feature 选择 parser。

## 开发

```bash
make check     # cargo check(std + 两个 no_std parser 配置)
make fmt       # cargo fmt --all
make lint      # cargo clippy
make clean     # cargo clean + 删 build/
```

## 许可

双许可,任选其一:

- Apache License 2.0([LICENSE-APACHE](LICENSE-APACHE))
- MIT License([LICENSE-MIT](LICENSE-MIT))
