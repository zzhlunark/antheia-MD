#!/usr/bin/env bash
set -euo pipefail

if [[ $# != 1 ]]; then
  echo "用法：bash scripts/linux/smoke-package-manager.sh 包.deb或包.rpm" >&2
  exit 1
fi

package=$(cd "$(dirname "$1")" && pwd)/$(basename "$1")
repo_dir=$(cd "$(dirname "$0")/../.." && pwd)
stage=$(mktemp -d)
trap 'rm -rf "$stage"' EXIT

case "$package" in
  *.deb)
    root="$stage/root"
    mkdir -p "$root"
    dpkg-deb --extract "$package" "$root"
    application="$root/usr/bin/antheia-md"
    desktop="$root/usr/share/applications/io.github.zzhlunark.antheia-md.desktop"
    license="$root/usr/share/doc/antheia-md/LICENSE"
    ;;
  *.rpm)
    root="$stage/root"
    mkdir -p "$root"
    (cd "$root" && rpm2cpio "$package" | cpio -id --quiet)
    application="$root/usr/bin/antheia-md"
    desktop="$root/usr/share/applications/io.github.zzhlunark.antheia-md.desktop"
    license="$root/usr/share/licenses/antheia-md/LICENSE"
    ;;
  *)
    echo "只支持 .deb 或 .rpm。" >&2
    exit 1
    ;;
esac

test -x "$application"
test -f "$desktop"
test -f "$license"
test -f "$(dirname "$license")/NOTICE" || test -f "$root/usr/share/doc/antheia-md/NOTICE"
test -f "$root/usr/share/doc/antheia-md/THIRD-PARTY-NOTICES.html"
desktop-file-validate "$desktop"

home="$stage/home"
fixture="$stage/document.md"
mkdir -p "$home"
cp "$repo_dir/tests/fixtures/blocks-smoke.md" "$fixture"
before=$(sha256sum "$fixture")
HOME="$home" XDG_CONFIG_HOME="$home/.config" XDG_DATA_HOME="$home/.local/share" \
  xvfb-run -a "$application" --shot "$stage/editor.png" "$fixture"
test -s "$stage/editor.png"
test "$before" = "$(sha256sum "$fixture")"
