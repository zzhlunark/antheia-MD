#!/usr/bin/env bash
# 分层边界检查。
#
# - 界面库 cpui 只在 antheia-view 与 antheia-app 里出现；下层 crate 不碰界面类型，才能无窗口单测。
# - 依赖只能自上而下：text、md、theme、io、media 不依赖其他 antheia crate，typeset 只依赖 md，
#   engine 只依赖 text、md、typeset。
# - 文件读写集中在 antheia-io、antheia-media 与应用层；文本、解析、排版、引擎都是纯内存。
# - 单个源文件一般不超过 500 行（vendor 除外）。确需超过的，第一行写 `//! 超过 500 行：原因`。
set -euo pipefail

cd "$(dirname "$0")/.."

fail=0
ok() { echo "✓ $1"; }
bad() { echo "✗ $1"; fail=1; }

# 去掉注释行再查，文件头里的说明文字不算。
code() { grep -rnE "$1" "${@:2}" --include='*.rs' 2>/dev/null | grep -vE '^[^:]+:[0-9]+:[[:space:]]*(//|/\*|\*)' || true; }

lower="antheia-text antheia-md antheia-theme antheia-io antheia-media antheia-typeset antheia-engine antheia-export"

# ── 1. cpui 只在视图与应用层 ─────────────────────────────
leak=""
for c in $lower; do
  leak+=$(code '\bcpui(_[a-z]+)?::' "crates/$c/src")
  grep -qE '^cpui' "crates/$c/Cargo.toml" && leak+="crates/$c/Cargo.toml 依赖了 cpui"$'\n'
done
[ -z "$leak" ] && ok "下层 crate 不依赖 cpui" || { bad "下层 crate 出现了 cpui："; echo "$leak"; }

# ── 2. 依赖方向 ──────────────────────────────────────────
allowed() {
  case "$1" in
    antheia-text|antheia-md|antheia-theme|antheia-io|antheia-media) echo "" ;;
    antheia-typeset) echo "antheia-md" ;;
    antheia-engine) echo "antheia-text antheia-md antheia-typeset" ;;
    antheia-export) echo "antheia-md antheia-engine antheia-media" ;;
  esac
}
dir_fail=0
for c in $lower; do
  for dep in $(grep -oE '^antheia-[a-z]+' "crates/$c/Cargo.toml" | sort -u); do
    if [[ " $(allowed "$c") " != *" $dep "* ]]; then
      bad "$c 不该依赖 $dep"
      dir_fail=1
    fi
  done
done
[ "$dir_fail" -eq 0 ] && ok "依赖方向自上而下"

# ── 3. 纯内存的层不读写文件 ──────────────────────────────
io=$(code 'std::fs|File::(open|create)|fs::(write|read|read_to_string)\b' \
  crates/antheia-text/src crates/antheia-md/src crates/antheia-typeset/src crates/antheia-theme/src \
  crates/antheia-engine/src | grep -v '/tests/' || true)
[ -z "$io" ] && ok "文本、解析、排版、引擎无文件读写" || { bad "纯内存的层里出现了文件读写："; echo "$io"; }

# ── 4. 单文件行数 ────────────────────────────────────────
long=$(find crates -name '*.rs' -not -path '*/target/*' -exec wc -l {} + | awk '$2 != "total" && $1 > 500 { print $1 " " $2 }' |
  while read -r n f; do head -1 "$f" | grep -q '^//! 超过 500 行：' || echo "  $n $f"; done)
[ -z "$long" ] && ok "源文件都不超过 500 行（或写明了原因）" || { bad "超过 500 行的源文件："; echo "$long"; }

if [ "$fail" -ne 0 ]; then
  echo
  echo "边界检查未通过。"
  exit 1
fi
echo
echo "边界检查通过。"
