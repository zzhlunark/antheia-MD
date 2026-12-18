#!/usr/bin/env bash
set -euo pipefail

if [[ "$(uname -s)" != Linux || "$(uname -m)" != x86_64 ]]; then
  echo "请在 x86_64 Linux 上运行构建。" >&2
  exit 1
fi
if [[ $# != 1 ]]; then
  echo "用法：bash scripts/linux/build-appimage.sh 输出目录" >&2
  exit 1
fi

repo_dir=$(cd "$(dirname "$0")/../.." && pwd)
mkdir -p "$1"
output_dir=$(cd "$1" && pwd)
log_dir="$output_dir/logs"
mkdir -p "$log_dir"
stage=$(mktemp -d "$output_dir/.antheia-appimage.XXXXXX")
trap 'rm -rf "$stage"' EXIT

cd "$repo_dir"
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$output_dir/cargo-target}"
export CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-2}"
target=x86_64-unknown-linux-gnu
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
  2>&1 | tee "$log_dir/build-appimage-$target.log"

name="Antheia-MD-$version-linux-x86_64"
appdir="$stage/$name.AppDir"
mkdir -p "$appdir/usr/bin" "$appdir/usr/share/applications" \
  "$appdir/usr/share/icons/hicolor/256x256/apps" "$appdir/usr/share/doc/antheia-md"
install -m 644 LICENSE NOTICE THIRD-PARTY-NOTICES.html "$appdir/usr/share/doc/antheia-md/"
install -m 755 "$CARGO_TARGET_DIR/$target/release/antheia-md" "$appdir/usr/bin/antheia-md"
install -m 644 scripts/linux/antheia-md.desktop "$appdir/io.github.zzhlunark.antheia-md.desktop"
sed 's/^Exec=.*/Exec=AppRun %F/' scripts/linux/antheia-md.desktop \
  > "$appdir/io.github.zzhlunark.antheia-md.desktop"
install -m 644 scripts/linux/antheia-md.desktop "$appdir/usr/share/applications/io.github.zzhlunark.antheia-md.desktop"
install -m 644 crates/antheia-app/assets/logo.png "$appdir/io.github.zzhlunark.antheia-md.png"
install -m 644 crates/antheia-app/assets/logo.png "$appdir/usr/share/icons/hicolor/256x256/apps/io.github.zzhlunark.antheia-md.png"
cat > "$appdir/AppRun" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
exec "$here/usr/bin/antheia-md" "$@"
EOF
chmod 755 "$appdir/AppRun"
desktop-file-validate "$appdir/io.github.zzhlunark.antheia-md.desktop"

tool="${APPIMAGETOOL:-}"
if [[ -z "$tool" ]]; then
  tool="$stage/appimagetool-x86_64.AppImage"
  curl --fail --location --retry 3 --output "$tool" \
    "https://github.com/AppImage/appimagetool/releases/download/1.9.1/appimagetool-x86_64.AppImage" \
    2>&1 | tee "$log_dir/appimagetool-download.log"
  echo "ed4ce84f0d9caff66f50bcca6ff6f35aae54ce8135408b3fa33abfc3cb384eb0  $tool" \
    | sha256sum --check --status
  chmod 755 "$tool"
fi
if [[ ! -x "$tool" ]]; then
  echo "APPIMAGETOOL 必须指向可执行文件。" >&2
  exit 1
fi
runtime="${APPIMAGE_RUNTIME:-}"
if [[ -z "$runtime" ]]; then
  runtime="$stage/runtime-x86_64"
  curl --fail --location --retry 3 --output "$runtime" \
    "https://github.com/AppImage/type2-runtime/releases/download/continuous/runtime-x86_64" \
    2>&1 | tee "$log_dir/appimage-runtime-download.log"
  echo "617aa77314d57c8b8e4fae9c3f0b35af7b30d5529cb69e98f64f92510ed98a46  $runtime" \
    | sha256sum --check --status
fi
if [[ ! -f "$runtime" ]]; then
  echo "APPIMAGE_RUNTIME 必须指向文件。" >&2
  exit 1
fi
output="$output_dir/$name.AppImage"
ARCH=x86_64 "$tool" --appimage-extract-and-run --runtime-file "$runtime" "$appdir" "$output" \
  2>&1 | tee "$log_dir/appimagetool.log"
chmod 755 "$output"
file "$output" | tee "$log_dir/appimage-info.log"
"$output" --appimage-version | tee -a "$log_dir/appimage-info.log"
echo "$output"
