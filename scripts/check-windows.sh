#!/bin/sh
# 在 Linux 上检查 Windows 专用代码（#[cfg(windows)] 的模块）能否编译。
# msvc 目标的 ring 需要 Windows SDK，这里用 mingw 的 gnu 目标代替，cfg(windows) 的代码一样会编译。
# 需要：rustup target add x86_64-pc-windows-gnu；apt install gcc-mingw-w64-x86-64
set -e
cargo check --workspace --target x86_64-pc-windows-gnu "$@"
