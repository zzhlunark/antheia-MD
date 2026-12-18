#!/usr/bin/env bash
set -euo pipefail

if [[ $# != 1 ]]; then
  echo "用法：bash scripts/linux/smoke-package.sh 安装包.tar.gz" >&2
  exit 1
fi
if ! command -v xvfb-run >/dev/null 2>&1; then
  echo "需要 xvfb-run 来运行离屏窗口冒烟检查。" >&2
  exit 1
fi

repo_dir=$(cd "$(dirname "$0")/../.." && pwd)
stage=$(mktemp -d)
output_dir="${ANTHEIA_SMOKE_OUTPUT:-}"
if [[ -n "$output_dir" ]]; then
  mkdir -p "$output_dir"
  output_dir=$(cd "$output_dir" && pwd)
  preserve_artifacts() {
    local status=$?
    for artifact in editor.png xvfb-application.log; do
      if [[ -f "$stage/$artifact" ]]; then
        cp "$stage/$artifact" "$output_dir/$artifact"
      fi
    done
    if [[ -f "$stage/home with spaces/.local/share/applications/io.github.zzhlunark.antheia-md.desktop" ]]; then
      cp "$stage/home with spaces/.local/share/applications/io.github.zzhlunark.antheia-md.desktop" \
        "$output_dir/installed.desktop"
    fi
    rm -rf "$stage"
    return "$status"
  }
  trap preserve_artifacts EXIT
else
  trap 'rm -rf "$stage"' EXIT
fi
tar -C "$stage" -xzf "$1"
package_dir=$(find "$stage" -mindepth 1 -maxdepth 1 -type d -print -quit)
test -x "$package_dir/antheia-md"
for document in LICENSE NOTICE THIRD-PARTY-NOTICES.html; do
  test -f "$package_dir/$document"
done
desktop-file-validate "$package_dir/io.github.zzhlunark.antheia-md.desktop"

home="$stage/home with spaces"
mkdir -p "$home"
HOME="$home" XDG_DATA_HOME="$home/.local/share" \
  bash "$package_dir/install.sh"
installed_binary="$home/.local/share/antheia-md/antheia-md"
desktop_file="$home/.local/share/applications/io.github.zzhlunark.antheia-md.desktop"
test -x "$installed_binary"
cmp "$package_dir/README.txt" "$home/.local/share/antheia-md/README.txt"
for document in LICENSE NOTICE THIRD-PARTY-NOTICES.html; do
  cmp "$package_dir/$document" "$home/.local/share/antheia-md/$document"
done
grep -Fq "Exec=\"$installed_binary\" %F" "$desktop_file"
test -f "$home/.local/share/icons/hicolor/256x256/apps/io.github.zzhlunark.antheia-md.png"

fixture_source="$repo_dir/tests/fixtures/blocks-smoke.md"
fixture="$stage/editor-smoke.md"
cp "$fixture_source" "$fixture"
before=$(sha256sum "$fixture")
HOME="$home" XDG_CONFIG_HOME="$home/.config" \
  XDG_DATA_HOME="$home/.local/share" \
  xvfb-run -a "$installed_binary" --shot "$stage/editor.png" "$fixture" \
  2>&1 | tee "$stage/xvfb-application.log"
test -s "$stage/editor.png"
python3 - "$stage/editor.png" <<'PY'
import struct
import sys

with open(sys.argv[1], "rb") as screenshot:
    header = screenshot.read(24)
if header[:8] != bytes((137, 80, 78, 71, 13, 10, 26, 10)):
    raise SystemExit("screenshot is not a PNG")
if struct.unpack(">II", header[16:24]) != (1200, 800):
    raise SystemExit("screenshot has unexpected dimensions")
PY
after=$(sha256sum "$fixture")
test "$before" = "$after"
