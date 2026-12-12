#!/usr/bin/env bash
set -euo pipefail

if [[ "$(uname -s)" != Darwin ]]; then
  echo "请在 macOS 上运行通用包构建。" >&2
  exit 1
fi
if [[ $# != 1 ]]; then
  echo "用法：bash scripts/macos/build-universal.sh 输出目录" >&2
  exit 1
fi

repo_dir=$(cd "$(dirname "$0")/../.." && pwd)
mkdir -p "$1"
output_dir=$(cd "$1" && pwd)
log_dir="$output_dir/logs"
mkdir -p "$log_dir"
stage=$(mktemp -d "$output_dir/.antheia-macos.XXXXXX")
mount_dir="$stage/mount"
mounted=false

cleanup() {
  if [[ "$mounted" == true ]]; then
    if ! hdiutil detach "$mount_dir" -quiet; then
      echo "磁盘映像仍挂载在 $mount_dir，保留临时目录。" >&2
      return
    fi
  fi
  rm -rf "$stage"
}
trap cleanup EXIT

cd "$repo_dir"
export MACOSX_DEPLOYMENT_TARGET=11.0
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$output_dir/cargo-target}"
cargo metadata --locked --no-deps --format-version 1 > "$stage/metadata.json"
version=$(python3 - "$stage/metadata.json" <<'PY'
import json
import sys

with open(sys.argv[1], encoding="utf-8") as metadata:
    packages = json.load(metadata)["packages"]
print(next(package["version"] for package in packages if package["name"] == "antheia-app"))
PY
)

for target in x86_64-apple-darwin aarch64-apple-darwin; do
  cargo build --locked --release -p antheia-app --target "$target" \
    2>&1 | tee "$log_dir/build-$target.log"
done

app="$stage/Antheia-MD.app"
contents="$app/Contents"
resources="$contents/Resources"
mkdir -p "$contents/MacOS" "$resources"
xcrun lipo -create \
  "$CARGO_TARGET_DIR/x86_64-apple-darwin/release/antheia-md" \
  "$CARGO_TARGET_DIR/aarch64-apple-darwin/release/antheia-md" \
  -output "$contents/MacOS/antheia-md"
chmod 755 "$contents/MacOS/antheia-md"
xcrun lipo -verify_arch x86_64 arm64 "$contents/MacOS/antheia-md"

iconset="$stage/Antheia.iconset"
mkdir -p "$iconset"
for size in 16 32 128 256 512; do
  double=$((size * 2))
  sips -z "$size" "$size" crates/antheia-app/assets/logo.png \
    --out "$iconset/icon_${size}x${size}.png" >/dev/null
  sips -z "$double" "$double" crates/antheia-app/assets/logo.png \
    --out "$iconset/icon_${size}x${size}@2x.png" >/dev/null
done
iconutil -c icns "$iconset" -o "$resources/Antheia.icns"
for notice in LICENSE NOTICE THIRD-PARTY-NOTICES.html; do
  install -m 644 "$notice" "$resources/$notice"
done

python3 - "$contents/Info.plist" "$version" <<'PY'
import plistlib
import sys

extensions = ["md", "markdown", "mdown", "mkd", "mdx"]
metadata = {
    "CFBundleDevelopmentRegion": "zh_CN",
    "CFBundleDisplayName": "Antheia-MD",
    "CFBundleExecutable": "antheia-md",
    "CFBundleIconFile": "Antheia.icns",
    "CFBundleIdentifier": "io.github.zzhlunark.antheia-md",
    "CFBundleInfoDictionaryVersion": "6.0",
    "CFBundleName": "Antheia-MD",
    "CFBundlePackageType": "APPL",
    "CFBundleShortVersionString": sys.argv[2],
    "CFBundleVersion": sys.argv[2],
    "LSMinimumSystemVersion": "11.0",
    "LSUIElement": False,
    "NSHighResolutionCapable": True,
    "NSPrincipalClass": "NSApplication",
    "CFBundleDocumentTypes": [{
        "CFBundleTypeName": "Markdown document",
        "CFBundleTypeRole": "Editor",
        "CFBundleTypeExtensions": extensions,
        "LSHandlerRank": "Alternate",
        "LSItemContentTypes": ["net.daringfireball.markdown"],
    }],
    "UTImportedTypeDeclarations": [{
        "UTTypeIdentifier": "net.daringfireball.markdown",
        "UTTypeDescription": "Markdown document",
        "UTTypeConformsTo": ["public.plain-text"],
        "UTTypeTagSpecification": {
            "public.filename-extension": extensions,
            "public.mime-type": ["text/markdown", "text/x-markdown"],
        },
    }],
}
with open(sys.argv[1], "wb") as output:
    plistlib.dump(metadata, output)
PY
plutil -lint "$contents/Info.plist"
codesign --force --sign - --timestamp=none "$app"
codesign --verify --deep --strict --verbose=2 "$app"

{
  sw_vers
  rustc -vV
  xcrun lipo -info "$contents/MacOS/antheia-md"
  xcrun vtool -show-build "$contents/MacOS/antheia-md"
  otool -L "$contents/MacOS/antheia-md"
  codesign -dv "$app" 2>&1
} > "$log_dir/package-info.txt"

name="Antheia-MD-$version-macos-universal"
ditto -c -k --sequesterRsrc --keepParent "$app" "$stage/$name.zip"
image_source="$stage/image"
mkdir -p "$image_source"
mv "$app" "$image_source/"
ln -s /Applications "$image_source/Applications"
hdiutil create -quiet -volname Antheia-MD -srcfolder "$image_source" \
  -format UDZO "$stage/$name.dmg"
hdiutil verify "$stage/$name.dmg"

mkdir -p "$mount_dir"
hdiutil attach -quiet -nobrowse -readonly -mountpoint "$mount_dir" "$stage/$name.dmg"
mounted=true
xcrun lipo -verify_arch x86_64 arm64 "$mount_dir/Antheia-MD.app/Contents/MacOS/antheia-md"
codesign --verify --deep --strict "$mount_dir/Antheia-MD.app"
test "$(readlink "$mount_dir/Applications")" = /Applications
hdiutil detach "$mount_dir" -quiet
mounted=false

mv "$stage/$name.dmg" "$output_dir/"
mv "$stage/$name.zip" "$output_dir/"
echo "$output_dir/$name.dmg"
echo "$output_dir/$name.zip"
