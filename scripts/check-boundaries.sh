#!/usr/bin/env bash
# 分层边界检查。
#
# 铁律：`gpui::` 只允许出现在 `antheia-app`。
#
# 理由：下层 crate 一旦沾上 GUI 类型，就再也无法单测、也无法在无显示
# 环境下跑。旧版（Slint）也有同一条规矩，`../antheia-md-slint/scripts/check-boundaries.sh`
# 是它的前身。踩过的坑正是「下层偷偷引了 UI 类型，于是纯逻辑测不了」。
set -euo pipefail

cd "$(dirname "$0")/.."

fail=0

# ── 1. gpui 只能出现在 antheia-app ────────────────────────
# 注意要**排除注释**：各层文件头都写着「本 crate 不依赖 gpui」这类说明，
# 按字面 grep 会把它们全判成违规。用 `grep -v` 滤掉以注释符开头的行。
violations=$(rg -n --no-heading 'gpui' \
  crates/antheia-markdown/src \
  crates/antheia-doc/src \
  crates/antheia-layout/src \
  crates/antheia-math/src \
  crates/antheia-theme/src \
  crates/antheia-io/src \
  crates/antheia-ext/src \
  2>/dev/null \
  | grep -vE '^[^:]+:[0-9]+:[[:space:]]*(//|/\*|\*)' \
  || true)

if [ -n "$violations" ]; then
  echo "✗ 下层 crate 里出现了 gpui 引用："
  echo "$violations"
  fail=1
else
  echo "✓ 下层 crate 无 gpui 引用"
fi

# ── 2. 下层 crate 的 Cargo.toml 不能依赖 gpui ────────────
for c in antheia-markdown antheia-doc antheia-layout antheia-math antheia-theme antheia-io antheia-ext; do
  if rg -q '^gpui' "crates/$c/Cargo.toml" 2>/dev/null; then
    echo "✗ crates/$c/Cargo.toml 依赖了 gpui"
    fail=1
  fi
done
[ "$fail" -eq 0 ] && echo "✓ 下层 crate 未依赖 gpui"

# ── 3. 下层 crate 不做文件 IO ─────────────────────────────
# 文件 IO 集中在 antheia-io。这样文档核心（antheia-doc）可以纯内存跑测试。
io_leak=$(rg -n --no-heading 'std::fs|File::open|File::create|fs::write|fs::read_to_string' \
  crates/antheia-markdown/src \
  crates/antheia-layout/src \
  crates/antheia-theme/src \
  2>/dev/null || true)
if [ -n "$io_leak" ]; then
  echo "✗ 纯逻辑层里出现了文件 IO："
  echo "$io_leak"
  fail=1
else
  echo "✓ 纯逻辑层无文件 IO"
fi

if [ "$fail" -ne 0 ]; then
  echo
  echo "边界检查未通过。"
  exit 1
fi
echo
echo "边界检查通过。"
