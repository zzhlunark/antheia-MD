#!/usr/bin/env python3
"""汇总 `scripts/bench.sh` 采到的 PERF 行。

单独成文件而不是塞在 shell 的 heredoc 里 —— 里面再嵌一层
`<<'PY'` 会把引号配对搞乱，已经踩过一次。

用法：bench_stat.py <日志目录> <行数> [<行数> ...]
"""
import os
import re
import statistics
import sys

PAT = re.compile(
    r"PERF frame=(\d+) paint_us=(\d+) layout_us=(\d+) parse_us=(\d+) "
    r"plan_us=(\d+) reindex_us=(\d+) visible=(\d+) total=(\d+) "
    r"cache_pct=([\d.]+) offset=([-\d.]+) latency_us=(\d+)\s*$"
)

# 行尾 `\s*$` 锚定：探针格式一旦多出/改名任何字段，这行直接掉出
# 匹配 → 走下面的「schema 不一致」报错，而不是被 search 静默容忍。
HDR = (
    f"{'行数':>7} {'总行':>7} {'布局ms':>9} {'帧数':>6} "
    f"{'重绘中位µs':>12} {'p95µs':>8} {'最大µs':>9} {'缓存%':>7} {'可见行':>7}"
)


def read_log(path):
    paints, layouts, totals, caches, visibles, scrolled = [], [], set(), [], [], []
    stages = []
    latencies = []
    for line in open(path, errors="ignore"):
        m = PAT.search(line)
        if not m:
            # 探针格式改了但脚本没跟上时，以前会静默统计出 0 帧 ——
            # 那正是「优化前后看起来一样」的假象来源，直接报错。
            if "PERF frame=" in line:
                raise SystemExit(
                    f"{path}: PERF 行与 bench_stat.py 的 schema 不一致：\n  {line.strip()}"
                )
            continue
        _, p, lay, pu, pl, ri, vis, tot, cache, off, lat = m.groups()
        paints.append(int(p))
        layouts.append(int(lay))
        totals.add(int(tot))
        caches.append(float(cache))
        visibles.append(int(vis))
        stages.append((int(pu), int(pl), int(ri)))
        if int(lat) > 0:
            latencies.append(int(lat))  # 非零 = 该帧呈现了一次编辑
        if float(off) > 0:  # 只统计滚动阶段，首帧含冷启动开销
            scrolled.append(int(p))
    if not paints:
        raise SystemExit(f"{path}: 未采到 PERF 帧（探针未开启或日志为空）")
    if not scrolled:
        # 全部 offset<=0：xdotool 的滚轮没生效（DISPLAY 接错、点击间隔
        # 太短被 X11 合并）。p95=0 的表格行不是「很快」，是「没滚」——
        # 必须喊出来，不然又是一个静默假象。
        print(f"{path}: 警告：未采到滚动帧（offset 全 <=0），p95 一列无效")
    return paints, layouts, totals, caches, visibles, scrolled, stages, latencies


def main():
    work = sys.argv[1]
    sizes = sys.argv[2:]
    print()
    print(HDR)
    print("-" * 82)
    for n in sizes:
        path = os.path.join(work, f"bench_{n}.log")
        if not os.path.exists(path):
            print(f"{n:>7}   (无日志)")
            continue
        paints, layouts, totals, caches, visibles, scrolled, stages, latencies = read_log(path)
        scrolled.sort()
        p95 = scrolled[int(len(scrolled) * 0.95)] if scrolled else 0
        latencies.sort()
        lat_med = statistics.median(latencies) if latencies else 0
        lat_p95 = latencies[int(len(latencies) * 0.95)] if latencies else 0
        print(
            f"{n:>7} {max(totals):>7} {max(layouts)/1000.0:>9.1f} {len(paints):>6} "
            f"{statistics.median(paints):>12.0f} {p95:>8} {max(paints):>9} "
            f"{statistics.mean(caches):>7.1f} {statistics.median(visibles):>7.0f}"
        )
        pu, pl, ri = zip(*stages)
        print(f"{'':>7} 分段: parse {max(pu)/1000:.1f}ms  plan {max(pl)/1000:.1f}ms  "
              f"reindex {max(ri)/1000:.1f}ms")
        if latencies:
            print(f"{'':>7} 延迟: 输入→呈现 中位 {lat_med:.0f}µs  p95 {lat_p95}µs  "
                  f"样本 {len(latencies)} 帧（0 = 本次未编辑）")
    print()
    print("说明：软件渲染（lavapipe），绝对值只反映 CPU 侧的排版/几何开销，")
    print("      不代表真实 GPU 帧率。有意义的是同一台机器改动前后的相对变化。")


if __name__ == "__main__":
    main()