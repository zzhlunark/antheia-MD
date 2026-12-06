//! 光标明灭：闪烁重置、帧定时器与动画唤醒。

use super::*;

impl Editor {
    /// 打字或移动光标后调用：重新开始静默期，光标**立刻**回到全亮。
    ///
    /// alpha 也不能平滑恢复：明灭是个周期 1.1s 的曲线，光标可能在
    /// alpha≈0.5 时被打断，平滑回 1.0 要好几帧，每帧一次全窗口重绘。
    /// 打字本来就该是「立刻亮起来」，直接赋值即可。
    pub(crate) fn reset_caret_blink(&mut self) {
        // **不碰 `blink_task`**。
        //
        // 这里原来有一句 `self.blink_task = None`，是整条动画链断掉的根因：
        // 丢弃 `gpui::Task` 只是 detach，那只正在睡的 `Timer::after` 照常
        // 会在原定时刻醒来，然后执行 `e.blink_task = None` —— 清掉的是别人
        // 刚安排好的那只的句柄。句柄一丢，就再没有人给它续命。
        //
        // 实测：中文标点上屏时 `after_edit` 先调这里再 `wake_caret_animation`，
        // 新任务在 ~780µs 后才被第一次 poll，而旧任务在原定时刻醒来把它顶掉
        // —— 日志里 `blink_arm wait=16` 之后 **340ms** 没有任何 `blink_woke`，
        // 光标先顿住、再一跳一跳地挪，五六百毫秒才到位。
        //
        // 定时器只归它自己管（见 `ensure_blink_timer`）。这里只重置明灭相位。
        self.blink_last = std::time::Instant::now();
        self.caret_anim.make_solid();
    }

    /// 启动光标动画定时器。只启动一次。
    ///
    /// 关键点：
    /// - **间隔自适应**：移动时 16ms，明灭时 55ms，空闲 300ms。
    /// - **只在状态真的变了才 notify**：静止时一次重绘都没有。
    ///   之前是 60ms 死循环无条件重绘，空闲也在满负荷跑，这才是延迟的来源。
    pub(crate) fn ensure_blink_timer(&mut self, cx: &mut Context<Self>) {
        if !self.focused || !self.is_editable() {
            self.blink_task = None;
            return;
        }
        // **已经有一只定时器在跑就什么都别做。**
        //
        // 这里返回是整条链唯一的生存规则：定时器只由它自己醒来后续命，
        // 外部永远不新增第二只。加一次「重排」就意味着丢掉一个处理中的
        // 句柄 —— 而 `gpui::Task` 丢弃只是 detach，睡眠不会中止 —— 于是
        // 那只被丢掉的定时器仍然醒来、仍然清 `blink_task`，把别人刚安排的
        // 那只顶掉。实测代价：`blink_arm wait=16` 之后 342ms 没有任何
        // `blink_woke`，动画链断在那里，光标先顿再跳。
        if self.blink_task.is_some() {
            return;
        }
        // 行过渡动画和光标明灭共用这一个定时器：两者都是「有变化才醒」，
        // 取两者中更急的那个间隔。不新开第二个定时器 —— 那会让空闲时
        // 也有两条链在跑。
        //
        // ## 追赶阶段必须分片，明灭阶段不能分片
        //
        // `blink_task` 一旦睡下去就**没法被外部打断**（`gpui::Task` 丢弃
        // 只是 detach），所以「睡多久」直接决定了光标响应有多钝：
        //
        // - 空闲时 `idle_ms > CARET_IDLE_MS`，`next_tick_ms` 给的是明灭间隔
        //   （55ms）或「距离开始明灭还差多久」（可能是 236ms）。用户恰好
        //   在这段睡眠里打字时，新目标要等睡眠结束才被追踪 —— 实测
        //   `blink_woke wait=236 slept_us=264154`，光标先顿 264ms 再挪。
        // - 追赶阶段（`moving()` 或还没到明灭时刻）间隔本来就 ≤40ms，
        //   分片没有额外代价。
        //
        // 所以**只在追赶阶段**把睡眠封顶在 `CARET_TICK_MS`；一旦进入纯明灭
        // （`idle_ms >= CARET_IDLE_MS` 且不在移动），就让定时器整段睡下去。
        // 否则每 16ms 醒一次，而明灭期间 `alpha` 每帧都在变，`advance` 会
        // 一直返回「变了」→ 每帧重绘 —— 实测空闲时白烧到 16.8 帧/秒。
        let base = self.caret_anim.next_tick_ms();
        let chasing = self.caret_anim.idle_ms < CARET_IDLE_MS;
        let wait = if chasing { base.min(CARET_TICK_MS) } else { base };
        // 记下这一只是不是「长睡」。只有长睡的才允许被 `wake_caret_animation`
        // 打断重排（见那里）；追赶阶段的是短睡，重排反而会丢句柄。
        self.blink_long_sleep = !chasing;
        self.blink_task = Some(cx.spawn(async move |this, cx| {
            gpui::Timer::after(std::time::Duration::from_millis(wait)).await;
            this.update(cx, |e, cx| {
                e.blink_task = None;
                let now = std::time::Instant::now();
                let dt = now.duration_since(e.blink_last).as_secs_f64() * 1000.0;
                e.blink_last = now;
                // 拖选中光标保持实心：它正在被拖动，明灭会让用户以为
                // 松手点没选上（ANEWTypora 同款处理）。
                let caret_moved = e.caret_anim.advance(dt, e.focused && !e.dragging);
                if caret_moved {
                    cx.notify();
                }
                e.ensure_blink_timer(cx);
            })
            .ok();
        }));
    }

    /// 光标目标变了：让动画尽快反映新的目标。
    ///
    /// 分两种情况：
    ///
    /// - **短睡（追赶阶段，≤16ms）**：什么都不用做，它马上就醒。**绝不能**
    ///   丢弃重排 —— `gpui::Task` 丢弃只是 detach，睡眠不会中止，被丢掉的
    ///   那只稍后醒来仍会清 `blink_task`，把新安排的顶掉。实测代价：
    ///   `blink_arm wait=16` 之后 342ms 没有任何一次唤醒，光标先顿再跳。
    /// - **长睡（纯明灭，可能上百毫秒）**：打断它，立刻按短的间隔重排。
    ///   不打断的话，用户正好在这段睡眠里打字就会明显顿住 —— 实测
    ///   `slept_us=264154`，光标先停 264ms 才开始挪。
    ///
    /// 这里只复位 `blink_last`，让醒来时的 `dt` 从「刚刚」开始算，
    /// 不把用户连打的这段时间当成一次插值步长。
    pub(crate) fn wake_caret_animation(&mut self, cx: &mut Context<Self>) {
        self.blink_last = std::time::Instant::now();
        if self.blink_task.is_some() && self.blink_long_sleep {
            // 长睡可以安全打断：它不会在近期醒来，丢掉它没有副作用
            self.blink_task = None;
            self.blink_long_sleep = false;
        }
        self.ensure_blink_timer(cx);
    }
}
