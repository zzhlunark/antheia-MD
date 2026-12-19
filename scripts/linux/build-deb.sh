#!/usr/bin/env bash
set -euo pipefail

if [[ "$(uname -s)" != Linux ]]; then
  echo "请在 Linux 上运行构建。" >&2
  exit 1
fi
architecture=$(uname -m)
case "$architecture" in
  x86_64) deb_architecture=amd64 ;;
  aarch64) deb_architecture=arm64 ;;
  *)
    echo "支持 x86_64 或 aarch64 Linux 构建。" >&2
    exit 1
    ;;
esac
if [[ $# != 1 ]]; then
  echo "用法：bash scripts/linux/build-deb.sh 输出目录" >&2
  exit 1
fi
command -v dpkg-deb >/dev/null || { echo "需要 dpkg-deb。" >&2; exit 1; }

repo_dir=$(cd "$(dirname "$0")/../.." && pwd)
mkdir -p "$1"
output_dir=$(cd "$1" && pwd)
log_dir="$output_dir/logs"
mkdir -p "$log_dir"
stage=$(mktemp -d "$output_dir/.antheia-deb.XXXXXX")
trap 'rm -rf "$stage"' EXIT

cd "$repo_dir"
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$output_dir/cargo-target}"
export CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-2}"
target="$architecture-unknown-linux-gnu"
cargo metadata --locked --no-deps --format-version 1 > "$stage/metadata.json"
version=$(python3 - "$stage/metadata.json" <<'PY'
import json
import sys

with open(sys.argv[1], encoding="utf-8") as metadata:
    packages = json.load(metadata)["packages"]
print(next(package["version"] for package in packages if package["name"] == "antheia-app"))
PY
)
cargo build --locked --release -p antheia-app --target "$target" \
  2>&1 | tee "$log_dir/build-deb-$target.log"

name="Antheia-MD-$version-linux-$architecture"
root="$stage/$name"
mkdir -p "$root/DEBIAN" "$root/usr/bin" "$root/usr/share/applications" \
  "$root/usr/share/icons/hicolor/256x256/apps" "$root/usr/share/doc/antheia-md"
install -m 755 "$CARGO_TARGET_DIR/$target/release/antheia-md" "$root/usr/bin/antheia-md"
install -m 644 scripts/linux/antheia-md.desktop "$root/usr/share/applications/io.github.zzhlunark.antheia-md.desktop"
install -m 644 crates/antheia-app/assets/logo.png "$root/usr/share/icons/hicolor/256x256/apps/io.github.zzhlunark.antheia-md.png"
install -m 644 LICENSE NOTICE THIRD-PARTY-NOTICES.html "$root/usr/share/doc/antheia-md/"
cat > "$root/usr/share/doc/antheia-md/README" <<'EOF'
Antheia-MD is a native Markdown editor.
EOF
cat > "$root/DEBIAN/control" <<EOF
Package: antheia-md
Version: $version
Section: editors
Priority: optional
Architecture: $deb_architecture
Maintainer: zzhlunark
Depends: libc6 (>= 2.35), libgcc-s1, libfontconfig1, libx11-6, libx11-xcb1, libxcursor1, libxi6, libxkbcommon0, libxkbcommon-x11-0, libwayland-client0, xdg-utils
Recommends: fonts-noto-cjk, xdg-desktop-portal, xwayland
Description: Native Markdown editor
 Antheia-MD is a CPU-rendered Markdown editor with source-aware editing.
EOF
desktop-file-validate "$root/usr/share/applications/io.github.zzhlunark.antheia-md.desktop"
output="$output_dir/$name.deb"
dpkg-deb --build --root-owner-group "$root" "$output" 2>&1 | tee "$log_dir/dpkg-deb.log"
dpkg-deb --info "$output" | tee "$log_dir/deb-info.log"
dpkg-deb --contents "$output" | tee "$log_dir/deb-files.log"
for document in LICENSE NOTICE THIRD-PARTY-NOTICES.html; do
  grep -Fq "/usr/share/doc/antheia-md/$document" "$log_dir/deb-files.log"
done
echo "$output"
