#!/bin/sh
# 用 cargo-about 重新生成 THIRD-PARTY-NOTICES.html（配置 about.toml，模板 scripts/about/notices.hbs）。
# 许可证不在接受列表或认不出时失败。需要：cargo install cargo-about --locked --features cli
set -e
cd "$(dirname "$0")/.."
cargo about generate --offline --locked --fail \
  -m crates/antheia-app/Cargo.toml -c about.toml \
  scripts/about/notices.hbs -o THIRD-PARTY-NOTICES.html
sed -i 's/[[:blank:]]*$//' THIRD-PARTY-NOTICES.html
