"""生成 markdown-doc.ico —— .md 文件的文档图标。

设计语言对齐 Typora / VS Code / Obsidian 的 md 文档图标：
白色圆角方块 + 深色的 **Markdown 官方标记**（M + 下箭头）。

注意：不直接使用 Typora 的图标文件 —— 那是有版权的商用素材；
Markdown 标记本身是自由授权（dcurtis/markdown-mark，WTFPL），
这里按同一设计语言用 PIL 重画。

用 4 倍超采样画 master 再缩到各尺寸，小尺寸（16/24）才不会糊成
一团。运行：`python scripts/installer/gen-doc-icon.py`
输出：`scripts/installer/assets/markdown-doc.ico`
"""

from pathlib import Path

from PIL import Image, ImageDraw

# ── 设计常量（1024 master 坐标系）─────────────────────────────
TILE = 1024          # master 画布
RADIUS = 224         # 圆角半径（≈22%，Typora 的方圆比）
TILE_FILL = (255, 255, 255, 255)
TILE_BORDER = (210, 210, 215, 255)   # 白底上要能看出边界
MARK = (58, 58, 63, 255)             # 近黑的 Markdown 标记

# Markdown 官方标记的几何（208x128 原始坐标系，dcurtis/markdown-mark）：
# 外框圆角矩形 + 左半块状 M + 右半下箭头。描边宽 12。
FRAME = (8, 8, 200, 120)
FRAME_RADIUS = 20
FRAME_STROKE = 12
# 块状 M：底(86) 顶(42)，字干宽 12，中缝 V 谷底 78
M_POLYGON = [
    (30, 86), (30, 42), (44, 42), (60, 60), (76, 42), (90, 42),
    (90, 86), (78, 86), (78, 58), (60, 78), (42, 58), (42, 86),
]
# 下箭头：竖杆 (142,42)-(156,68)，三角头 (124,66)-(172,66)-(148,98)
ARROW_STEM = (142, 42, 156, 68)
ARROW_HEAD = [(124, 66), (172, 66), (148, 98)]

SIZES = [256, 128, 64, 48, 32, 24, 16]


def draw_master() -> Image.Image:
    img = Image.new("RGBA", (TILE, TILE), (0, 0, 0, 0))
    d = ImageDraw.Draw(img)
    d.rounded_rectangle(
        (0, 0, TILE - 1, TILE - 1),
        radius=RADIUS,
        fill=TILE_FILL,
        outline=TILE_BORDER,
        width=6,
    )
    # 标记整体居中：208x128 的坐标系放到 ~76% 宽
    scale = TILE * 0.76 / 208
    mw, mh = 208 * scale, 128 * scale
    ox, oy = (TILE - mw) / 2, (TILE - mh) / 2

    def s(v: float) -> float:
        return v * scale

    d.rounded_rectangle(
        (ox + s(FRAME[0]), oy + s(FRAME[1]), ox + s(FRAME[2]), oy + s(FRAME[3])),
        radius=s(FRAME_RADIUS),
        outline=MARK,
        width=max(1, round(s(FRAME_STROKE))),
    )
    d.polygon([(ox + s(x), oy + s(y)) for x, y in M_POLYGON], fill=MARK)
    d.rectangle(
        (ox + s(ARROW_STEM[0]), oy + s(ARROW_STEM[1]),
         ox + s(ARROW_STEM[2]), oy + s(ARROW_STEM[3])),
        fill=MARK,
    )
    d.polygon([(ox + s(x), oy + s(y)) for x, y in ARROW_HEAD], fill=MARK)
    return img


def main() -> None:
    master = draw_master()
    out = Path(__file__).parent / "assets" / "markdown-doc.ico"
    master.save(
        out,
        format="ICO",
        sizes=[(n, n) for n in SIZES],
    )
    print(f"written {out} sizes={SIZES}")


if __name__ == "__main__":
    main()
