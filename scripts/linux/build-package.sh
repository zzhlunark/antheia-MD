#!/usr/bin/env bash
set -euo pipefail

if [[ "$(uname -s)" != Linux ]]; then
  echo "请在 Linux 上运行构建。" >&2
  exit 1
fi
architecture=$(uname -m)
case "$architecture" in
  x86_64|aarch64) ;;
  *)
    echo "支持 x86_64 或 aarch64 Linux 构建。" >&2
    exit 1
    ;;
esac
if [[ $# != 1 ]]; then
  echo "用法：bash scripts/linux/build-package.sh 输出目录" >&2
  exit 1
fi

repo_dir=$(cd "$(dirname "$0")/../.." && pwd)
mkdir -p "$1"
output_dir=$(cd "$1" && pwd)
log_dir="$output_dir/logs"
mkdir -p "$log_dir"
stage=$(mktemp -d "$output_dir/.antheia-linux.XXXXXX")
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
  2>&1 | tee "$log_dir/build-$target.log"

name="Antheia-MD-$version-linux-$architecture"
package="$stage/$name"
mkdir -p "$package"
install -m 755 "$CARGO_TARGET_DIR/$target/release/antheia-md" "$package/antheia-md"
install -m 755 scripts/linux/install.sh "$package/install.sh"
install -m 644 scripts/linux/antheia-md.desktop "$package/io.github.zzhlunark.antheia-md.desktop"
install -m 644 crates/antheia-app/assets/logo.png "$package/antheia-md.png"
install -m 644 LICENSE NOTICE THIRD-PARTY-NOTICES.html "$package/"
cat > "$package/README.txt" <<EOF
Antheia-MD for Linux $architecture

Run ./antheia-md to launch. To add Antheia-MD to your application menu and
register Markdown files as an available open action, run ./install.sh.
The installer uses your user data directory and does not require sudo.
It does not change the default application for Markdown files.

Requirements: an X11 or Wayland graphical session with XWayland available.
Clipboard access uses X11, including from a Wayland window through XWayland.
Install fontconfig, system fonts and xdg-utils for opening links and files.
File dialogs use the desktop portal when available, then zenity or kdialog.
Standard system libraries including glibc are also required.
EOF
desktop-file-validate "$package/io.github.zzhlunark.antheia-md.desktop"
{
  uname -a
  rustc -vV
  file "$package/antheia-md"
  sha256sum "$package/antheia-md"
  ldd -r "$package/antheia-md" 2>&1 | tee "$log_dir/ldd.log"
  if grep -qE 'undefined symbol|symbol lookup error' "$log_dir/ldd.log"; then
    echo "Unresolved dynamic symbol." >&2
    exit 1
  fi
  if ldd "$package/antheia-md" | grep -q 'not found'; then
    echo "Unresolved shared library dependency." >&2
    exit 1
  fi
  if ldd "$package/antheia-md" | grep -Eiq 'libgtk|libQt|webkit|electron'; then
    echo "Unexpected heavyweight GUI runtime dependency." >&2
    exit 1
  fi
  readelf --dyn-syms --wide "$package/antheia-md"
  readelf --version-info "$package/antheia-md"
} > "$log_dir/package-info.txt"
glibc_max=$(readelf --dyn-syms --wide "$package/antheia-md" \
  | awk '$7 == "UND" && $5 != "WEAK" && match($8, /GLIBC_[0-9]+(\.[0-9]+)+/) { print substr($8, RSTART, RLENGTH) }' \
  | sort -Vu \
  | tail -n 1)
if [[ -z "$glibc_max" ]]; then
  echo "No GLIBC symbol version requirement found." >&2
  exit 1
fi
if [[ -n "${ANTHEIA_MAX_GLIBC:-}" ]]; then
  glibc_newer=$(printf '%s\n' "$glibc_max" "$ANTHEIA_MAX_GLIBC" | sort -V | tail -n 1)
  if [[ "$glibc_newer" != "$ANTHEIA_MAX_GLIBC" ]]; then
    echo "glibc requirement exceeds configured baseline ${ANTHEIA_MAX_GLIBC}: $glibc_max" >&2
    exit 1
  fi
fi
printf 'Maximum required glibc symbol version: %s\n' "$glibc_max" >> "$log_dir/package-info.txt"
tar -C "$stage" -czf "$stage/$name.tar.gz" "$name"
tar -tzf "$stage/$name.tar.gz" > "$log_dir/package-files.txt"
mv "$stage/$name.tar.gz" "$output_dir/"
echo "$output_dir/$name.tar.gz"
