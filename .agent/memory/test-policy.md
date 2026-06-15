---
name: test-policy
description: hzc 严格执行全局「禁测试」P0,BOSS 已拍板删除全部 #[test]
type: feedback
---

hzc 虽是开源(有 LICENSE + repository),但 2026-06-15 BOSS 明确选择**严格执行全局 CLAUDE.md [P0]「任何语言的测试都禁」**,删除了 archive.rs / lib.rs 里原有的 `#[cfg(test)] mod tests`。没采用全局规则里「开源需复评」的例外。

不要再往 hzc 加 `#[test]` / `#[cfg(test)]`。验证靠 `make build` + CLI roundtrip + `/tmp` 一次性脚本(用完即删)。
