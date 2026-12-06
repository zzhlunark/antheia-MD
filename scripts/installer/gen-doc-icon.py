"""生成 markdown-doc.ico：.md 文件的文档图标。

每个尺寸单独按像素网格画（不从大图缩小）：纸页、折角、深色标签和白色的 M↓ 的边都落在
整像素上，16px 也清楚、不糊、不偏。所有尺寸同一个造型（白纸 + 应用 logo 同色的标签），
资源管理器里换视图时图标不会突然变样。

Markdown 标记本身是自由授权（dcurtis/markdown-mark，WTFPL），这里按同一设计语言重画。

运行：`py -3 scripts/installer/gen-doc-icon.py`
输出：`scripts/installer/assets/markdown-doc.ico`
"""

from pathlib import Path

from PIL import Image, ImageDraw

SIZES = [256, 128, 64, 48, 40, 32, 24, 20, 16]

# 16、20 逐像素画：B 边框，W 纸，F 折角，K 标签，M 白字，G 绿箭头。
PIXELS = {
    16: [
        ".BBBBBBBBBB.....",
        ".BWWWWWWWWBB....",
        ".BWWWWWWWWBFB...",
        ".BWWWWWWWWBFFB..",
        ".BWWWWWWWWBBBBB.",
        ".BWWWWWWWWWWWWB.",
        ".BWWWWWWWWWWWWB.",
        ".BKKKKKKKKKKKKB.",
        ".BKMMKMMKKKGKKB.",
        ".BKMKMKMKKKGKKB.",
        ".BKMKKKMKKGGGKB.",
        ".BKMKKKMKKKGKKB.",
        ".BKKKKKKKKKKKKB.",
        ".BWWWWWWWWWWWWB.",
        ".BWWWWWWWWWWWWB.",
        ".BBBBBBBBBBBBBB.",
    ],
    20: [
        "..BBBBBBBBBBBB......",
        "..BWWWWWWWWWWBB.....",
        "..BWWWWWWWWWWBFB....",
        "..BWWWWWWWWWWBFFB...",
        "..BWWWWWWWWWWBFFFB..",
        "..BWWWWWWWWWWBBBBBB.",
        "..BWWWWWWWWWWWWWWWB.",
        "..BWWWWWWWWWWWWWWWB.",
        "..BWWWWWWWWWWWWWWWB.",
        "..BKKKKKKKKKKKKKKKB.",
        "..BKKMMKKMMKKKGKKKB.",
        "..BKKMKMMKMKKKGKKKB.",
        "..BKKMKKKKMKKKGKKKB.",
        "..BKKMKKKKMKKGGGKKB.",
        "..BKKMKKKKMKKKGKKKB.",
        "..BKKKKKKKKKKKKKKKB.",
        "..BWWWWWWWWWWWWWWWB.",
        "..BWWWWWWWWWWWWWWWB.",
        "..BWWWWWWWWWWWWWWWB.",
        "..BBBBBBBBBBBBBBBBB.",
    ],
}


def pixel_frame(rows: list[str]) -> Image.Image:
    colors = {"B": BORDER, "W": PAPER, "F": FOLD, "K": INK, "M": WHITE, "G": GREEN}
    img = Image.new("RGBA", (len(rows[0]), len(rows)), (0, 0, 0, 0))
    for y, row in enumerate(rows):
        for x, c in enumerate(row):
            if c in colors:
                img.putpixel((x, y), colors[c])
    return img
SS = 8  # 超采样倍数：几何都是整像素，缩回来时边缘不会被抹开

PAPER = (255, 255, 255, 255)
BORDER = (176, 180, 190, 255)
FOLD = (226, 229, 235, 255)
INK = (41, 48, 62, 255)        # 与应用 logo 的 a 同色
GREEN = (130, 186, 124, 255)   # logo 叶子的绿
WHITE = (255, 255, 255, 255)


def frame(s: int) -> Image.Image:
    img = Image.new("RGBA", (s * SS, s * SS), (0, 0, 0, 0))
    d = ImageDraw.Draw(img)

    def r(*v):  # 目标像素坐标 → 超采样坐标
        return [round(x * SS) for x in v]

    x0 = round(s * 0.14)
    x1 = s - x0
    y0 = 0 if s < 24 else round(s * 0.03)
    y1 = s - y0
    bw = max(1, round(s / 64))
    f = max(4, round(s * 0.28))
    rad = max(1, round(s * 0.05))

    # 纸页：先画边框色的整块，再缩进 bw 填白，边框就是精确的 bw 像素。
    d.rounded_rectangle(r(x0, y0, x1, y1), radius=rad * SS, fill=BORDER)
    d.rounded_rectangle(r(x0 + bw, y0 + bw, x1 - bw, y1 - bw), radius=max(0, rad - bw) * SS, fill=PAPER)
    # 折角：挖掉右上角，再画折下来的三角。
    d.polygon(r(x1 - f, y0, x1 + 1, y0, x1 + 1, y0 + f), fill=(0, 0, 0, 0))
    d.polygon(r(x1 - f, y0, x1, y0 + f, x1 - f, y0 + f), fill=BORDER)
    d.polygon(r(x1 - f + bw, y0 + bw * 2.4, x1 - bw * 2.4, y0 + f - bw, x1 - f + bw, y0 + f - bw), fill=FOLD)
    # 斜边：纸页被挖开处补上边框。
    d.line(r(x1 - f, y0 + bw / 2, x1 - bw / 2, y0 + f), fill=BORDER, width=bw * SS)

    # 深色标签：横跨纸页下半部分。
    inset = max(1, round(s * 0.07))
    bx0, bx1 = x0 + inset, x1 - inset
    bh = max(6, round(s * 0.36))
    by1 = y1 - max(2, round(s * 0.12))
    by0 = by1 - bh
    d.rounded_rectangle(r(bx0, by0, bx1, by1), radius=max(1, round(s * 0.045)) * SS, fill=INK)

    # 白色的 M 和绿色的 ↓。笔画宽 t，各部分都按整像素放，左右留白相等。
    t = max(1, round(s * 0.05))
    pad_y = max(1, round(bh * 0.22))
    gy0, gy1 = by0 + pad_y, by1 - pad_y
    gh = gy1 - gy0
    room = bx1 - bx0
    aw = 2 * t + 1 if s < 64 else 3 * t
    gap = max(1, round(t * 0.8))
    mw = min(round(room * 0.42), room - aw - gap - 2 * max(1, round(room * 0.12)))
    total = mw + gap + aw
    gx = bx0 + (room - total) // 2
    # M：两根竖笔 + 中间 V（谷底在高度 60% 处）。
    d.rectangle(r(gx, gy0, gx + t, gy1), fill=WHITE)
    d.rectangle(r(gx + mw - t, gy0, gx + mw, gy1), fill=WHITE)
    mid = gx + mw / 2
    vy = gy0 + gh * 0.62
    d.polygon(r(gx, gy0, gx + t * 1.15, gy0, mid, vy - t * 1.1, mid, vy + t * 0.25), fill=WHITE)
    d.polygon(r(gx + mw, gy0, gx + mw - t * 1.15, gy0, mid, vy - t * 1.1, mid, vy + t * 0.25), fill=WHITE)
    # ↓：竖杆 + 三角头。
    ax = gx + mw + gap
    cx = ax + aw / 2
    head = max(2, round(gh * 0.45))
    d.rectangle(r(cx - t / 2, gy0, cx + t / 2, gy1 - head + 0.5), fill=GREEN)
    d.polygon(r(ax, gy1 - head, ax + aw, gy1 - head, cx, gy1), fill=GREEN)
    return img.resize((s, s), Image.Resampling.BOX)


def main() -> None:
    frames = [pixel_frame(PIXELS[n]) if n in PIXELS else frame(n) for n in SIZES]
    out = Path(__file__).parent / "assets" / "markdown-doc.ico"
    frames[0].save(out, format="ICO", append_images=frames[1:], sizes=[(n, n) for n in SIZES])
    # 预览图：各尺寸放大并排，检查对齐用。
    sheet = Image.new("RGBA", (sum((n * 4 if n <= 64 else n) + 12 for n in SIZES), 264), (245, 246, 248, 255))
    x = 0
    for n, im in zip(SIZES[::-1], frames[::-1]):
        big = im.resize((n * 4, n * 4), Image.Resampling.NEAREST) if n <= 64 else im
        sheet.alpha_composite(big, (x, 0))
        x += big.width + 12
    import tempfile
    sheet.save(Path(tempfile.gettempdir()) / "doc-icon-preview.png")
    print(f"written {out} sizes={SIZES}")


if __name__ == "__main__":
    main()
