#!/usr/bin/env bash
# Windows 原生 release 构建（从 WSL 通过 interop 调用 Windows 上的 cargo）。
#
# ## 为什么需要这条
#
# gpui 0.2.2 的 release 构建需要 `fxc.exe` 预编译 HLSL 着色器，
# 而那台 Windows 没装 Windows SDK（`Windows Kits` 里只有 .NET 的
# NETFXSDK，VS 目录只有 Installer）。所以 release 没法交叉编译。
#
# 绕过办法见 vendor/gpui/PATCH.md：让 `[profile.release]` 开
# `debug-assertions`，gpui 就改走 debug 那条路（从 exe 内嵌的 HLSL
# 运行时编译），`fxc.exe` 就不需要了。
#
# ## 前提
#
# - Windows 侧已装 Rust（实测：rustc 1.97.1 + x86_64-pc-windows-msvc）
# - 项目要在 NTFS 上（\\wsl$ 上编译不了）
set -euo pipefail

SRC_DIR=${ANTHEIA_SRC:-$HOME/projects/web/antheia-md}
WIN_DIR=${ANTHEIA_WIN_DIR:-/mnt/c/Users/admin/antheia-build/antheia-md}
CMD=/mnt/c/Windows/System32/cmd.exe

echo "==> 同步源码（排除 target / .git）"
mkdir -p "$WIN_DIR"
tar -C "$SRC_DIR" --exclude=./target --exclude=./.git -cf - . | tar -C "$WIN_DIR" -xf -

echo "==> Windows 原生 release 构建（约 6 分钟）"
WIN_CMD_DIR=$(echo "$WIN_DIR" | sed 's|^/mnt/c/||; s|/|\\|g')
"$CMD" /c "cd /d C:\\\\$WIN_CMD_DIR && cargo build --release -p antheia-app"

EXE="$WIN_DIR/target/release/antheia-md.exe"
[ -f "$EXE" ] || { echo "✗ 没找到产物 $EXE"; exit 1; }

echo
echo "==> 校验"
# manifest：缺了 Windows 起不来（TaskDialogIndirect 只在 comctl32 v6）
if ! objdump -x "$EXE" | grep -q "ID: 0x000018"; then
  echo "✗ manifest 未嵌入 —— 在 Windows 上会启动失败"; exit 1
fi
echo "✓ manifest 已嵌入"
# HLSL：缺了 debug 那条着色器路径读不到源码
if ! grep -q cbuffer "$EXE"; then
  echo "✗ HLSL 未嵌入 —— DirectWriteTextSystem 会初始化失败"; exit 1
fi
echo "✓ HLSL 已嵌入"

SIZE=$(du -h "$EXE" | cut -f1)
echo "✓ $EXE ($SIZE)"

DST=${ANTHEIA_DESKTOP:-/mnt/c/Users/admin/Desktop/antheia-md-test}
mkdir -p "$DST"
cp "$EXE" "$DST/antheia-md.exe"
echo "✓ 已拷到 $DST"
