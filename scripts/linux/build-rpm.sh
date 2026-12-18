#!/usr/bin/env bash
set -euo pipefail

if [[ "$(uname -s)" != Linux || "$(uname -m)" != x86_64 ]]; then
  echo "请在 x86_64 Linux 上运行构建。" >&2
  exit 1
fi
if [[ $# != 1 ]]; then
  echo "用法：bash scripts/linux/build-rpm.sh 输出目录" >&2
  exit 1
fi
command -v rpmbuild >/dev/null || { echo "需要 rpmbuild。" >&2; exit 1; }

repo_dir=$(cd "$(dirname "$0")/../.." && pwd)
mkdir -p "$1"
output_dir=$(cd "$1" && pwd)
log_dir="$output_dir/logs"
mkdir -p "$log_dir"
stage=$(mktemp -d "$output_dir/.antheia-rpm.XXXXXX")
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
  2>&1 | tee "$log_dir/build-rpm-$target.log"

name="Antheia-MD-$version-linux-x86_64"
top="$stage/rpmbuild"
mkdir -p "$top/BUILD" "$top/BUILDROOT" "$top/RPMS" "$top/SOURCES" "$top/SPECS" "$top/SRPMS"
install -m 755 "$CARGO_TARGET_DIR/$target/release/antheia-md" "$top/SOURCES/antheia-md"
install -m 644 scripts/linux/antheia-md.desktop "$top/SOURCES/io.github.zzhlunark.antheia-md.desktop"
install -m 644 crates/antheia-app/assets/logo.png "$top/SOURCES/io.github.zzhlunark.antheia-md.png"
install -m 644 LICENSE NOTICE THIRD-PARTY-NOTICES.html "$top/SOURCES/"
cat > "$top/SOURCES/README" <<'EOF'
Antheia-MD is a native Markdown editor.
EOF
cat > "$top/SPECS/antheia-md.spec" <<EOF
%global _licensedir %{_datadir}/licenses
Name:           antheia-md
Version:        $version
Release:        1%{?dist}
Summary:        Native Markdown editor
License:        Apache-2.0
URL:            https://github.com/zzhlunark/antheia-MD
Requires:       glibc >= 2.39
Requires:       libfontconfig.so.1()(64bit)
Requires:       libX11.so.6()(64bit)
Requires:       libX11-xcb.so.1()(64bit)
Requires:       libXcursor.so.1()(64bit)
Requires:       libXi.so.6()(64bit)
Requires:       libxkbcommon.so.0()(64bit)
Requires:       libxkbcommon-x11.so.0()(64bit)
Requires:       libwayland-client.so.0()(64bit)
Requires:       xdg-utils

%description
Antheia-MD is a CPU-rendered Markdown editor with source-aware editing.

%prep

%build

%install
install -D -m 755 %{_sourcedir}/antheia-md %{buildroot}%{_bindir}/antheia-md
install -D -m 644 %{_sourcedir}/io.github.zzhlunark.antheia-md.desktop %{buildroot}%{_datadir}/applications/io.github.zzhlunark.antheia-md.desktop
install -D -m 644 %{_sourcedir}/io.github.zzhlunark.antheia-md.png %{buildroot}%{_datadir}/icons/hicolor/256x256/apps/io.github.zzhlunark.antheia-md.png
install -D -m 644 %{_sourcedir}/README %{buildroot}%{_docdir}/antheia-md/README
install -D -m 644 %{_sourcedir}/LICENSE %{buildroot}%{_licensedir}/antheia-md/LICENSE
install -D -m 644 %{_sourcedir}/NOTICE %{buildroot}%{_docdir}/antheia-md/NOTICE
install -D -m 644 %{_sourcedir}/THIRD-PARTY-NOTICES.html %{buildroot}%{_docdir}/antheia-md/THIRD-PARTY-NOTICES.html

%files
%{_bindir}/antheia-md
%{_datadir}/applications/io.github.zzhlunark.antheia-md.desktop
%{_datadir}/icons/hicolor/256x256/apps/io.github.zzhlunark.antheia-md.png
%{_docdir}/antheia-md/README
%license %{_licensedir}/antheia-md/LICENSE
%doc %{_docdir}/antheia-md/NOTICE
%doc %{_docdir}/antheia-md/THIRD-PARTY-NOTICES.html
EOF
desktop-file-validate "$top/SOURCES/io.github.zzhlunark.antheia-md.desktop"
rpmbuild --define "_topdir $top" --define "_rpmdir $top/RPMS" -bb "$top/SPECS/antheia-md.spec" \
  2>&1 | tee "$log_dir/rpmbuild.log"
output="$output_dir/$name.rpm"
rpm_file=$(find "$top/RPMS" -type f -name '*.rpm' -print -quit)
test -n "$rpm_file"
cp "$rpm_file" "$output"
rpm -qip "$output" | tee "$log_dir/rpm-info.log"
rpm -qlp "$output" | tee "$log_dir/rpm-files.log"
grep -Fq "/usr/share/licenses/antheia-md/LICENSE" "$log_dir/rpm-files.log"
grep -Fq "/usr/share/doc/antheia-md/NOTICE" "$log_dir/rpm-files.log"
grep -Fq "/usr/share/doc/antheia-md/THIRD-PARTY-NOTICES.html" "$log_dir/rpm-files.log"
echo "$output"
