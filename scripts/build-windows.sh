#!/usr/bin/env bash
# 交叉编译 Windows 版。
#
# ## 必须用 dev profile，不能用 release
#
# gpui 的 build.rs 用 `#[cfg(target_os = "windows")]` 判断**宿主**而不是**编译目标**，
# 所以从 Linux 编译 Windows 时，它生成着色器与嵌入 manifest 的那段被整个编译掉了。
# 而着色器需要 `fxc.exe`（Windows HLSL 编译器）。
#
# debug 构建绕开了：`include!(...shaders_bytes.rs)` 挂在
# `#[cfg(not(debug_assertions))]` 后面，且 debug 下 gpui 改用 D3DCompile
# 在运行时编译 HLSL。
#
# manifest 我们自己补，见 crates/antheia-app/build.rs。
# 不补的话程序在 Windows 上根本起不来（无法定位程序输入点 TaskDialogIndirect）。
set -euo pipefail

cd "$(dirname "$0")/.."

TARGET=x86_64-pc-windows-msvc
OUT=target/$TARGET/debug/antheia-md.exe

echo "==> 交叉编译（dev profile）"
cargo xwin build -p antheia-app --target "$TARGET"

echo
echo "==> 校验 manifest 是否真的嵌进去了"
# 资源类型 ID 0x18 = 24 = RT_MANIFEST。
# 没有它，Windows 会绑到 legacy comctl32 v5，而 gpui 导入的
# TaskDialogIndirect 只存在于 v6 —— 程序直接起不来。
if objdump -x "$OUT" | grep -q "ID: 0x000018"; then
  echo "✓ manifest 已嵌入（RT_MANIFEST / ID 1）"
else
  echo "✗ manifest 缺失 —— 在 Windows 上会启动失败"
  exit 1
fi

# gpui debug 构建会在**运行时**从编译机的磁盘路径读 HLSL
# （env!("CARGO_MANIFEST_DIR") 被烤进二进制）。交叉编译时那个路径在
# Windows 上不存在 -> 程序报「Error creating DirectWriteTextSystem」，
# 而报错与病因完全无关。我们打了本地补丁改成从内存编译，
# 见 vendor/gpui/PATCH.md。校验方法：exe 里应该能找到 HLSL 的源码片段。
if grep -q "cbuffer" "$OUT"; then
  echo "✓ HLSL 源码已嵌入 exe（debug 从内存编译着色器）"
else
  echo "✗ exe 里找不到 HLSL 源码 —— debug 构建会在 Windows 上启动失败"
  echo "  检查 vendor/gpui 的本地补丁是否还在"
  exit 1
fi

SIZE=$(du -h "$OUT" | cut -f1)
echo "✓ $OUT ($SIZE)"

# ── 拷一份到桌面，方便双击测试 ────────────────────────
# 一次性 12 MB 的产物移交，不是在 Windows 盘上做开发。
WIN_DST=${ANTHEIA_WIN_DEST:-/mnt/c/Users/admin/Desktop/antheia-md-test}
if [ -d "$(dirname "$WIN_DST")" ] && [ -w "$(dirname "$WIN_DST")" ]; then
  mkdir -p "$WIN_DST"
  cp "$OUT" "$WIN_DST/antheia-md.exe"
  printf '@echo off\r\nset ANTHEIA_PERF=1\r\nantheia-md.exe %%*\r\n' > "$WIN_DST/run-perf.bat"
  printf '@echo off\r\nantheia-md.exe %%*\r\n' > "$WIN_DST/run.bat"
  echo "✓ 已拷到 $WIN_DST"
fi
