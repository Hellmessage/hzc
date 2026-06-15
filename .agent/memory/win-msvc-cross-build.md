---
name: win-msvc-cross-build
description: 在这台 macOS 上交叉编译 Windows MSVC 包的前置条件与命令
type: reference
---

发布目标里 Windows 用 **MSVC**(`x86_64-pc-windows-msvc` / `aarch64-pc-windows-msvc`,非 `-gnu`),由 `scripts/build-release.sh` 经 `cargo-xwin` 交叉编译。

在 macOS 上出 .exe 的前置条件(2026-06-15 实测可行):
- `cargo-xwin` 已装。
- 需要 LLVM 工具:`brew install llvm`(给 clang-cl / llvm-lib)**和** `brew install lld`(给 `lld-link` —— 注意 `lld-link` 不在 llvm formula 里,在独立的 lld formula)。
- 构建前把两者加进 PATH:
  `export PATH="/opt/homebrew/opt/llvm/bin:/opt/homebrew/opt/lld/bin:$PATH"`
- 然后 `make release-x86_64-pc-windows-msvc` / `make release-aarch64-pc-windows-msvc`(或 `release-all`)。首次会下载 Windows SDK+CRT(cargo-xwin 缓存)。

产物落 `build/bin/hzc-win-{amd64,arm64}-<ver>.exe`,均为 PE32+。**注意:本机无法运行 Windows 程序,产物只验证了 PE 格式正确,运行/roundtrip 未实测**(需在 Windows 或 wine 上跑)。
