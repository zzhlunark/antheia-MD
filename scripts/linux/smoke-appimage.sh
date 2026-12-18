#!/usr/bin/env bash
set -euo pipefail

if [[ $# != 1 ]]; then
  echo "用法：bash scripts/linux/smoke-appimage.sh AppImage" >&2
  exit 1
fi
image=$(cd "$(dirname "$1")" && pwd)/$(basename "$1")
repo_dir=$(cd "$(dirname "$0")/../.." && pwd)
stage=$(mktemp -d)
trap 'rm -rf "$stage"' EXIT

test -x "$image"
"$image" --appimage-version
cd "$stage"
"$image" --appimage-extract >/dev/null
test -x squashfs-root/AppRun
test -x squashfs-root/usr/bin/antheia-md
test -f squashfs-root/io.github.zzhlunark.antheia-md.desktop
for document in LICENSE NOTICE THIRD-PARTY-NOTICES.html; do
  test -f "squashfs-root/usr/share/doc/antheia-md/$document"
done
desktop-file-validate squashfs-root/io.github.zzhlunark.antheia-md.desktop
mkdir -p "$stage/home"
cp "$repo_dir/tests/fixtures/blocks-smoke.md" "$stage/document.md"
HOME="$stage/home" XDG_CONFIG_HOME="$stage/home/.config" \
  XDG_DATA_HOME="$stage/home/.local/share" \
  xvfb-run -a "$image" --appimage-extract-and-run --shot "$stage/editor.png" "$stage/document.md"
test -s "$stage/editor.png"
cmp "$repo_dir/tests/fixtures/blocks-smoke.md" "$stage/document.md"
