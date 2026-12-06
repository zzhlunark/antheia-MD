#!/usr/bin/env bash
# 生成 README 用的截图：用应用自带的无头截图，把 tests/fixtures/readme/ 里的样本画成 docs/images/ 下的图。
#
# 用法：bash scripts/readme-shot.sh [antheia-md 可执行文件]
# 需要 python3 和 Pillow（裁剪用）。
set -euo pipefail

cd "$(dirname "$0")/.."
exe=${1:-target/release/antheia-md}
src=tests/fixtures/readme
out=docs/images
mkdir -p "$out"

# 光标放在样本里第一次出现 $2 的地方之后（字节偏移），截完只留 $4 这块区域（左,上,右,下）。
shot() {
  local at
  at=$(python3 -c "import sys; s=open(sys.argv[1],'rb').read(); print(s.find(sys.argv[2].encode()) + len(sys.argv[2].encode()))" "$src/$1.md" "$2")
  "$exe" --shot "$out/$3.png" "$src/$1.md" --dark --size=1280x820 "--select=$at,$at" 2>/dev/null
  python3 -c "import sys; from PIL import Image; p=sys.argv[1]; Image.open(p).crop(tuple(map(int, sys.argv[2].split(',')))).save(p, optimize=True)" "$out/$3.png" "$4"
  echo "✓ $out/$3.png"
}

# 欢迎页：明亮模式、不带侧栏。用临时的设置目录，最近打开列表指向几篇样本，
# 不碰本机的设置。
welcome() {
  # 样本放在固定的 /tmp/文档/笔记，欢迎页上显示的路径才干净。
  local tmp notes=/tmp/文档/笔记
  tmp=$(mktemp -d)
  mkdir -p "$notes"
  cp "$src"/*.md "$notes/"
  python3 - "$tmp" "$notes" <<'PY'
import json, os, sys
tmp, notes = sys.argv[1], sys.argv[2]
settings = {
    "autosave": True, "sidebar": False, "sidebar_tab": "outline", "view_mode": "edit",
    "font_size": 16.0, "font_family": "", "dark_theme": False, "typewriter": False,
    "focus_mode": False, "auto_pair": True, "smart_punct": True, "image_location": "assets",
    "indent_guides": False, "check_updates": False, "backspace_rush": True, "autosave_ms": 1200,
    "line_numbers": False, "show_file_extensions": False, "sidebar_w": 216.0, "window": None,
    "debug": False, "latex_delimiters": False, "reduce_motion": False, "confirm_links": True,
    "pdf_header": "", "pdf_footer": "", "file_order": {},
    "recent": [{"path": os.path.join(notes, n + ".md"), "opened_at": 0, "cursor": 0, "scroll": 0.0}
               for n in ["山居笔记", "读书清单", "番茄记录"]],
}
for d in ("Antheia-MD", "antheia-md"):
    os.makedirs(os.path.join(tmp, d), exist_ok=True)
    with open(os.path.join(tmp, d, "settings.json"), "w", encoding="utf-8") as f:
        json.dump(settings, f, ensure_ascii=False)
PY
  APPDATA="$tmp" XDG_CONFIG_HOME="$tmp" "$exe" --shot "$out/welcome.png" --welcome --size=1280x820 2>/dev/null
  rm -rf "$tmp" /tmp/文档
  echo "✓ $out/welcome.png"
}

welcome
shot 山居笔记 "风是有"   reveal 350,120,1150,425
shot 读书清单 "**第二部" table  350,120,980,425
shot 番茄记录 "株高"     rich   350,120,1110,440
