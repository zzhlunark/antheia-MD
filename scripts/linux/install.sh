#!/usr/bin/env bash
set -euo pipefail

package_dir=$(cd "$(dirname "$0")" && pwd)
data_dir="${XDG_DATA_HOME:-$HOME/.local/share}"
install_dir="$data_dir/antheia-md"
application_dir="$data_dir/applications"
icon_dir="$data_dir/icons/hicolor/256x256/apps"
desktop_file="$application_dir/io.github.zzhlunark.antheia-md.desktop"

mkdir -p "$install_dir" "$application_dir" "$icon_dir"
if [[ "$package_dir" != "$(cd "$install_dir" && pwd)" ]]; then
  install -m 755 "$package_dir/antheia-md" "$install_dir/antheia-md"
  install -m 644 "$package_dir/README.txt" "$install_dir/README.txt"
  install -m 644 "$package_dir/LICENSE" "$package_dir/NOTICE" \
    "$package_dir/THIRD-PARTY-NOTICES.html" "$install_dir/"
fi
install -m 644 "$package_dir/antheia-md.png" "$icon_dir/io.github.zzhlunark.antheia-md.png"

# Desktop Entry 的 Exec 路径需要引用空格，并转义反斜杠、双引号和百分号。
executable="$install_dir/antheia-md"
executable="${executable//\\/\\\\}"
executable="${executable//\"/\\\"}"
executable="${executable//%/%%}"
while IFS= read -r line; do
  if [[ "$line" == Exec=* ]]; then
    printf 'Exec="%s" %%F\n' "$executable"
  else
    printf '%s\n' "$line"
  fi
done < "$package_dir/io.github.zzhlunark.antheia-md.desktop" > "$desktop_file"
chmod 644 "$desktop_file"

if command -v update-desktop-database >/dev/null 2>&1; then
  update-desktop-database "$application_dir"
fi
if command -v gtk-update-icon-cache >/dev/null 2>&1; then
  gtk-update-icon-cache -f -t "$data_dir/icons/hicolor" >/dev/null 2>&1 || true
fi
printf '已安装到 %s，可从应用菜单打开 Antheia-MD。\n' "$install_dir"
