#!/bin/sh
# 用 cargo-about 重新生成 THIRD-PARTY-NOTICES.html（配置 about.toml，模板 scripts/about/notices.hbs）。
# 许可证不在接受列表或认不出时失败。需要：cargo install cargo-about --locked --features cli
set -e
cd "$(dirname "$0")/.."
trap 'rm -f THIRD-PARTY-NOTICES.base.html' EXIT
cargo about generate --offline --locked --fail \
  -m crates/antheia-app/Cargo.toml -c about.toml \
  scripts/about/notices.hbs -o THIRD-PARTY-NOTICES.base.html
if command -v py >/dev/null 2>&1 && py -3 -c 'import sys' >/dev/null 2>&1; then
  py -3 -B scripts/complete-notices.py THIRD-PARTY-NOTICES.base.html THIRD-PARTY-NOTICES.html
elif command -v python3 >/dev/null 2>&1 && python3 -c 'import sys' >/dev/null 2>&1; then
  python3 -B scripts/complete-notices.py THIRD-PARTY-NOTICES.base.html THIRD-PARTY-NOTICES.html
elif command -v python >/dev/null 2>&1 && python -c 'import sys' >/dev/null 2>&1; then
  python -B scripts/complete-notices.py THIRD-PARTY-NOTICES.base.html THIRD-PARTY-NOTICES.html
else
  echo "需要能运行 Python 3 的 python3 或 python 命令。" >&2
  exit 1
fi
