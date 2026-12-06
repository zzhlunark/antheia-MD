#!/usr/bin/env python3
"""生成长文性能测试文档（配合 tests/fixtures/render-coverage.md 第 13 节）。

内容按固定模板循环（标题/正文/列表/表格/代码块/数学/引用），混合
CJK 与 ASCII、长行与短行 —— 不同块型走不同的排版路径，单一内容
（比如纯段落）测不出表格列宽缓存或代码高亮的性能。

确定性输出（无随机）：同一参数两次生成逐字节一致，基准数字可复现。

用法：
    python scripts/gen-long-doc.py                     # 20000 行 → target/perf-long.md
    python scripts/gen-long-doc.py --lines 5000        # → target/perf-long.md
    python scripts/gen-long-doc.py --out target/a.md   # 指定输出
"""

import argparse
from pathlib import Path

# 一个循环单元的行数与字节量按模板估算；生成时按目标行数截断。
UNIT = """# 第 {n} 节 · 性能采样

这是第 {n} 节的正文段落，包含中文、english 与数字 1234567890 的混排，
用于测试普通段落的折行与增量排版路径。这一句故意写得很长很长很长，
在窄窗口下应当折成多个视觉行，折行行高由实测回报，滚动时不应跳动。

第二段是短段。

- 第 {n} 节的列表项一
- 列表项二
  - 嵌套项，缩进要跟着走
- [ ] 任务项：点击方框切换，{n} 是编号

> 第 {n} 节的引用块：左侧竖线，背景与相邻引用连续。

> [!NOTE] 第 {n} 条提示
> 提示块正文，标题行可点击折叠。

| 列甲 | 列乙 | 列丙 |
| --- | :---: | ---: |
| 第 {n} 行 | 居中值 | 右对齐的长数字 1234567890123456789 |
| 宽单元格的内容比较长，应当折行而不是撑爆列宽 | b | c |

```rust
fn sample_{n}() -> u32 {{
    let x = {n};        // 注释也是内容
    x.wrapping_mul(2654435761) % 100000
}}
```

$$
f_{{{n}}}(x) = \\sum_{{i=1}}^{{n}} \\frac{{x^i}}{{i!}}
$$

行内公式 $e^{{i\\pi}} + 1 = 0$ 混在正文里，按基线对齐参与折行。

---
"""

UNIT_LINES = UNIT.count("\n")


def main() -> None:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--lines", type=int, default=20000, help="目标物理行数")
    ap.add_argument("--out", default="target/perf-long.md", help="输出路径")
    args = ap.parse_args()

    units = max(1, args.lines // UNIT_LINES)
    parts = [f"# 长文性能测试文档（生成参数 --lines {args.lines}）\n\n"]
    parts.append("内容为固定模板循环，确定性生成；配合 README 的性能验收清单使用。\n\n")
    for n in range(1, units + 1):
        parts.append(UNIT.format(n=n))

    text = "".join(parts)
    out = Path(args.out)
    out.parent.mkdir(parents=True, exist_ok=True)
    out.write_text(text, encoding="utf-8", newline="\n")

    lines = text.count("\n")
    print(f"已生成 {out}：{lines} 行，{len(text.encode('utf-8'))} 字节，{units} 个模板单元")


if __name__ == "__main__":
    main()
