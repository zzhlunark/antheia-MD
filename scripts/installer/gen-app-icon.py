"""生成应用图标：a + 白花 + 绿叶（正式设计稿）。

源设计稿在 `assets/antheia-logo.webp`（1254²，圆角外透明）。
同一份 ico 写到两处：

- `assets/antheia-app.ico`                      → Inno Setup / 快捷方式
- `crates/antheia-app/windows/antheia-icon.ico` → exe 内嵌资源（`antheia.rc`）

每个尺寸单独渲染，不把 1024 大图直接塞给 ICO 让它自己缩：
16/24/32 会先把四周留白收紧一点，让深色的 a 多占几个像素，
再做一次轻锐化 —— 否则小图标里 a 的弧边会糊成一团。

**改完图标别只跑这个脚本**：exe 内嵌的不是 ico，而是
`crates/antheia-app/windows/antheia.res`（预生成的 COFF 资源对象）。
必须再到那个目录跑一次 `llvm-rc antheia.rc` 重新生成 .res，
然后重新 `cargo build --release`；少这一步 exe 图标永远是旧的。

运行：`py -3 scripts/installer/gen-app-icon.py`
"""

from pathlib import Path

from PIL import Image, ImageFilter

HERE = Path(__file__).parent
ROOT = HERE.parent.parent
SRC = HERE / "assets" / "antheia-logo.webp"
OUTPUTS = [
    HERE / "assets" / "antheia-app.ico",
    ROOT / "crates" / "antheia-app" / "windows" / "antheia-icon.ico",
]
SIZES = [256, 128, 64, 48, 32, 24, 16]
MASTER = 1024


def master() -> Image.Image:
    return Image.open(SRC).convert("RGBA").resize(
        (MASTER, MASTER), Image.Resampling.LANCZOS
    )


def render(size: int, base: Image.Image) -> Image.Image:
    src = base
    if size <= 32:
        # 圆角方块内还有一圈留白，16px 时每个像素都很贵。
        inset = int(MASTER * 0.045)
        src = src.crop((inset, inset, MASTER - inset, MASTER - inset)).resize(
            (MASTER, MASTER), Image.Resampling.LANCZOS
        )
    out = src.resize((size, size), Image.Resampling.LANCZOS)
    if size <= 32:
        out = out.filter(ImageFilter.UnsharpMask(radius=0.6, percent=120, threshold=2))
    return out


def main() -> None:
    base = master()
    frames = {n: render(n, base) for n in SIZES}
    first = frames[SIZES[0]]
    rest = [frames[n] for n in SIZES[1:]]
    for out in OUTPUTS:
        first.save(
            out,
            format="ICO",
            append_images=rest,
            sizes=[(n, n) for n in SIZES],
        )
        print(f"written {out} sizes={SIZES}")


if __name__ == "__main__":
    main()
