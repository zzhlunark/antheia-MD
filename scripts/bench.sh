#!/usr/bin/env bash
# 性能基线。
#
# ## 为什么需要它
#
# 前面几个 bug（滚动时整屏空白、代码块没光标、延迟高）我都是靠截图肉眼判断的，
# 既慢又不可靠 —— 而且「变卡了」这种事在 60 行文档上根本看不出来。
# 有了这份基线，之后每次改动都能立刻看到「重绘慢了 3 倍」这种信号。
#
# ## 用法
#
#     ./scripts/bench.sh              # 默认档位
#     ./scripts/bench.sh 5000         # 指定行数
#
# 结果写到 docs/PERF.md，并和上一次对比。
set -euo pipefail

SRC_DIR=${ANTHEIA_SRC:-$HOME/projects/web/antheia-md}
BIN=$SRC_DIR/target/debug/antheia-md
WORK=${ANTHEIA_BENCH_DIR:-/tmp/antheia-bench}
DISPLAY_NUM=${ANTHEIA_BENCH_DISPLAY:-:97}

[ -x "$BIN" ] || { echo "✗ 先构建：cargo build -p antheia-app"; exit 1; }

# 造一篇「什么都有」的长文档：标题/正文/表格/代码块/列表/引用，
# 这样才能覆盖到全部排版分支，而不是只测纯文本。
gen_doc() {
    local lines=$1 out=$2
    python3 - "$lines" "$out" <<'PY'
import sys
n = int(sys.argv[1]); out = sys.argv[2]
buf = []
i = 1
while len(buf) < n:
    buf.append(f"## 小节 {i}")
    buf.append(f"这是第 {i} 节的正文，包含中文与 English mixed text，"
               f"用来覆盖折行、行高与中英混排的度量。")
    if i % 5 == 0:
        buf += ["| 名称 | 数量 | 单价 |", "| --- | ---: | :---: |",
                f"| 项目{i} | {i} | {i}.50 |", f"| 其他{i} | {i*2} | {i*2}.25 |"]
    if i % 7 == 0:
        buf += ["```rust", f"fn f{i}() {{ println!({i}); }}", "```"]
    if i % 3 == 0:
        buf.append(f"- 列表项 {i}")
    if i % 11 == 0:
        buf.append(f"> 引用块 {i}")
    buf.append("")
    i += 1
open(out, "w").write("\n".join(buf[:n]))
PY
}

# 跑一个档位：开窗口 → 逐段滚动 → 收集每帧耗时
run_one() {
    local lines=$1
    local doc="$WORK/bench_$lines.md"
    local log="$WORK/bench_$lines.log"
    gen_doc "$lines" "$doc"

    # Xvfb + lavapipe：这里测的是**我们的代码**（排版 + 几何 + 命中测试），
    # 不是 GPU 填充速度 —— 软件渲染的绝对值没有参考意义，
    # 有意义的是同一台机器上改动前后的**相对变化**。
    unset WAYLAND_DISPLAY
    # **必须 export**：xdotool 在后面才被调用，只给应用那一条命令加
    # DISPLAY= 的话，xdotool 会去连默认的 :0，滚轮事件一个都发不到 ——
    # 采出来的 offset 全是 -0.0，统计看着「很快」其实是没滚。踩过一次。
    export DISPLAY="$DISPLAY_NUM"
    Xvfb "$DISPLAY_NUM" -screen 0 1400x900x24 -nolisten tcp >/dev/null 2>&1 &
    local xvfb_pid=$!
    sleep 3

    LIBGL_ALWAYS_SOFTWARE=1 ANTHEIA_PERF=1 "$BIN" "$doc" >"$log" 2>&1 &
    local app_pid=$!
    sleep 14

    local wid
    wid=$(xdotool search --name "antheia" | head -1 || true)
    if [ -n "$wid" ]; then
        xdotool windowfocus "$wid" 2>/dev/null || true
        xdotool mousemove --window "$wid" 700 400 2>/dev/null || true
        sleep 1.5
        # 滚到底再滚回来，覆盖不同的可见区间。
        # 每次点击之间要留够时间：X11 下连续点击会被合并，
        # 间隔太短会**一个都没生效**（采不到 offset>0 的帧，
        # 统计出来全是空 —— 这个坑踩过一次）。
        for _ in $(seq 1 20); do xdotool click 5 2>/dev/null; sleep 0.35; done
        sleep 1.5
        for _ in $(seq 1 12); do xdotool click 4 2>/dev/null; sleep 0.35; done
        sleep 1.5
    fi

    kill $app_pid 2>/dev/null || true
    pkill -P $xvfb_pid 2>/dev/null || true
    kill $xvfb_pid 2>/dev/null || true
    wait 2>/dev/null || true
}

mkdir -p "$WORK"
SIZES=(${@:-500 2000 8000})
echo "档位: ${SIZES[*]}"

for n in "${SIZES[@]}"; do
    echo "==> $n 行"
    run_one "$n"
done

# ── 统计 ──────────────────────────────────────────────
python3 "$(dirname "$0")/bench_stat.py" "$WORK" "${SIZES[@]}"
