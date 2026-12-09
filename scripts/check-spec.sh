#!/usr/bin/env bash
# 编辑行为规范引用的测试必须真实存在，双语规范必须成对出现。
#
# 规则下面的「测试：」或「Tests:」一行列出测试名，这里逐个到 crates/ 下找 `fn 名字(`。
set -euo pipefail

cd "$(dirname "$0")/.."

fail=0

for doc in docs/*.md; do
  case "$doc" in
    *.en.md) continue ;;
  esac
  english="${doc%.md}.en.md"
  if [ ! -f "$english" ]; then
    echo "✗ 中文规范没有对应英文文件：$doc"
    fail=1
  fi
done

names=$(grep -hE '^(测试：|Tests:)' docs/editing*.md | grep -oE '`[a-z0-9_]+`' | tr -d '`' | sort -u)
for n in $names; do
  if ! grep -rqE "fn $n\(" crates --include='*.rs'; then
    echo "✗ 规范里的测试不存在：$n"
    fail=1
  fi
done

count=$(echo "$names" | grep -c . || true)
[ "$fail" = 0 ] && echo "✓ 规范引用的 $count 个测试都存在"
exit "$fail"
