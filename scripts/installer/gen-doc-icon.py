"""生成 markdown-doc.ico —— .md 文件的文档图标。

**大尺寸（64 以上）**：竖立的白色纸页 + 右上角折角（dog-ear，
经典文档图标的语言），纸上印深色的 **Markdown 官方标记**（M + 下箭头）。

**小尺寸（48 以下）**：换成深色圆角方块 + 白色粗笔画的 M↓。
纸页、折角和带外框的官方标记缩到 16px 全是 1px 细线，在资源管理器
的列表/图标视图里就是一团灰；缩略图要的是**一块能认出来的颜色**加上
一个轮廓清楚的符号，所以小尺寸单独重画，不缩放 master。

注意：不直接使用 Typora 的图标文件 —— 那是有版权的商用素材；
Markdown 标记本身是自由授权（dcurtis/markdown-mark，WTFPL），
这里按同一设计语言用 PIL 重画。

运行：`py -3 scripts/installer/gen-doc-icon.py`
输出：`scripts/installer/assets/markdown-doc.ico`
"""

from pathlib import Path

from PIL import Image, ImageDraw

# ── 设计常量（1024 master 坐标系）─────────────────────────────
TILE = 1024          # master 画布
PAPER = (142, 42, 882, 982)   # 纸页：竖长方形（3:4 偏瘦）
RADIUS = 48          # 纸页圆角（小圆角，纸张感）
FOLD = 176           # 右上角折角尺寸
PAPER_FILL = (255, 255, 255, 255)
PAPER_BORDER = (203, 203, 210, 255)
FOLD_FILL = (233, 233, 238, 255)     # 折角背面（略深才读得出「折」）
MARK = (58, 58, 63, 255)             # 近黑的 Markdown 标记
INK = (41, 48, 62, 255)              # 小尺寸底：与应用 logo 的 a 同色
WHITE = (255, 255, 255, 255)
SMALL_MAX = 48                       # 不超过这个尺寸走小尺寸专用版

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


def draw_paper(d: ImageDraw.ImageDraw) -> None:
    """纸页 + 右上角折角。"""
    x0, y0, x1, y1 = PAPER
    d.rounded_rectangle(PAPER, radius=RADIUS, fill=PAPER_FILL, outline=PAPER_BORDER, width=6)
    # 折角：先把右上角**擦透明**（ImageDraw 是覆盖写，alpha 0 即挖掉），
    # 再画翻下来的折页三角形 + 斜边描边。
    d.polygon([(x1 - FOLD, y0), (x1, y0), (x1, y0 + FOLD)], fill=(0, 0, 0, 0))
    d.polygon(
        [(x1 - FOLD, y0), (x1 - FOLD, y0 + FOLD), (x1, y0 + FOLD)],
        fill=FOLD_FILL,
        outline=PAPER_BORDER,
        width=4,
    )


def draw_mark(img: Image.Image, d: ImageDraw.ImageDraw) -> None:
    """Markdown 标记（M + 下箭头）印在纸页中央。"""
    px0, py0, px1, py1 = PAPER
    # 折角占掉了右上角，标记整体略往下沉：垂直中心放在纸页的 54% 处
    scale = (px1 - px0) * 0.66 / 208
    mw, mh = 208 * scale, 128 * scale
    ox = (px0 + px1 - mw) / 2
    oy = py0 + (py1 - py0) * 0.54 - mh / 2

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


def draw_master() -> Image.Image:
    img = Image.new("RGBA", (TILE, TILE), (0, 0, 0, 0))
    d = ImageDraw.Draw(img)
    draw_paper(d)
    draw_mark(img, d)
    return img


def draw_small_master() -> Image.Image:
    """缩略图专用：深色圆角块 + 白色粗笔画 M↓（去掉细线外框）。"""
    img = Image.new("RGBA", (TILE, TILE), (0, 0, 0, 0))
    d = ImageDraw.Draw(img)
    box = (64, 64, TILE - 64, TILE - 64)
    d.rounded_rectangle(box, radius=180, fill=INK, outline=(120, 132, 150, 255), width=12)
    # 粗笔画在 16px 里仍有 1px 以上；`joint=curve` 避免折角出现缺口。
    d.line(
        [(196, 676), (196, 344), (356, 540), (516, 344), (516, 676)],
        fill=WHITE,
        width=78,
        joint="curve",
    )
    d.rectangle((642, 336, 718, 548), fill=WHITE)
    d.polygon([(566, 530), (794, 530), (680, 690)], fill=WHITE)
    return img


def draw_tiny_master() -> Image.Image:
    """16/24 专用：连箭头也省掉，只留一个占满方块的粗 M。

    两个符号挤在 16px 里会互相粘连成一块白斑；这个尺寸先保证
    「深色块 + 一个认得出的字母」。
    """
    img = Image.new("RGBA", (TILE, TILE), (0, 0, 0, 0))
    d = ImageDraw.Draw(img)
    box = (64, 64, TILE - 64, TILE - 64)
    d.rounded_rectangle(box, radius=180, fill=INK, outline=(120, 132, 150, 255), width=12)
    d.line(
        [(220, 720), (220, 300), (512, 530), (804, 300), (804, 720)],
        fill=WHITE,
        width=110,
        joint="curve",
    )
    return img


def main() -> None:
    big = draw_master()
    small = draw_small_master()
    tiny = draw_tiny_master()
    frames = {
        n: (tiny if n <= 24 else small if n <= SMALL_MAX else big).resize(
            (n, n), Image.Resampling.LANCZOS
        )
        for n in SIZES
    }
    first = frames[SIZES[0]]
    rest = [frames[n] for n in SIZES[1:]]
    out = Path(__file__).parent / "assets" / "markdown-doc.ico"
    first.save(
        out,
        format="ICO",
        append_images=rest,
        sizes=[(n, n) for n in SIZES],
    )
    print(f"written {out} sizes={SIZES}")


if __name__ == "__main__":
    main()
