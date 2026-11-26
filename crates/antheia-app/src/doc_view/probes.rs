//! 每帧诊断与探针：几何转储、光标稳定性、输入延迟与性能 / 复现输出。

use super::*;

impl DocView {
    // `ANTHEIA_DUMP_GEOM=1`：把本帧的滚动位置与实际算出来的行区间写进 stderr。
    // 用来核对「应该看见的行」和「真的画了的行」是否一致。
    pub(crate) fn dump_geom(&self, rows: &[PaintedRow], cx: &App) {
        let e = self.editor.read(cx);
        if std::env::var_os("ANTHEIA_DUMP_GEOM").is_some() && e.perf.frames % 30 == 0 {
            let first = rows.first();
            let last = rows.last();
            eprintln!(
                "[geom] offset={:.1} dist={:.1} vh={:.1} rows={} span={}..={}",
                f32::from(e.scroll.offset().y),
                (-f32::from(e.scroll.offset().y)).max(0.0),
                e.viewport_height,
                rows.len(),
                first.map(|r| r.box_.line).unwrap_or(0),
                last.map(|r| r.box_.line).unwrap_or(0),
            );
        }
        // `ANTHEIA_DUMP_GEOM=2`：把**行号栏的几何**也逐行打出来。
        // 用来核对「行号画在哪」与「它标的那一行在哪」是否一致 ——
        // 这是「行号错位」唯一能拿到数字的口子（肉眼看不出 2px）。
        //
        // 2026-10-15 就是靠它定位的：当时 26 行里 `num_x` 跟着
        // `text_left` 在 520~586 之间飘（差 66px），而正确值恒为
        // `right_edge`。留着它以备用同样的方式复查。
        if std::env::var("ANTHEIA_DUMP_GEOM").ok().as_deref() == Some("2")
            && e.perf.frames % 30 == 0
        {
            let base_left = rows
                .first()
                .map(|r| r.box_.text_left - r.box_.indent_px)
                .unwrap_or(0.0);
            let right_edge = base_left - GUTTER_GAP;
            eprintln!(
                "[gutter] show={} base_left={base_left:.1} right_edge={right_edge:.1}",
                e.show_line_numbers
            );
            for r in rows.iter().take(40) {
                if r.box_.height == 0.0 {
                    continue;
                }
                eprintln!(
                    "[gutter] line={:>3} y_top={:>7.2} lh={:>5.2} \
                     text_left={:>7.2} indent={:>5.1} | num_y={:>7.2} num_x={:>7.2}",
                    r.box_.line + 1,
                    r.box_.y_top,
                    r.box_.line_height,
                    r.box_.text_left,
                    r.box_.indent_px,
                    // 与 `paint_line_numbers` 同一套算法
                    r.box_.y_top,
                    right_edge,
                );
            }
        }
    }

    /// 收口本帧「输入 → 呈现」延迟（无编辑的帧归零）。
    pub(crate) fn close_input_latency(&self, cx: &mut App) {
        self.editor.update(cx, |e, _| {
            if let Some(t0) = e.last_edit_instant.take() {
                let us = t0.elapsed().as_micros() as u128;
                e.perf.input_paint_us = us;
                #[cfg(test)]
                if us > 0 {
                    e.latency_capture_count += 1;
                }
            } else {
                e.perf.input_paint_us = 0;
            }
        });
    }

    /// 性能 / 复现探针（`ANTHEIA_PERF=1` / `ANTHEIA_REPRO=1`）。
    pub(crate) fn emit_perf_probes(&self, cx: &App) {
        let e = self.editor.read(cx);
        if e.show_perf {
            let line = format!(
                "PERF frame={} paint_us={} layout_us={} parse_us={} plan_us={} reindex_us={} visible={} total={} cache_pct={:.1} offset={:.1} latency_us={}",
                e.perf.frames,
                e.perf.frame_us,
                e.perf.layout_us,
                e.perf.parse_us,
                e.perf.plan_us,
                e.perf.reindex_us,
                e.perf.visible_lines,
                e.perf.total_lines,
                e.perf.shape_cache_hit_rate * 100.0,
                -f32::from(e.scroll.offset().y),
                e.perf.input_paint_us,
            );
            // `ANTHEIA_PERF=1`（bench.sh）只进 stderr，格式固定供统计；
            // 设置面板的开发者开关**额外**落 debug.log —— 带时间戳与
            // 窗口标识，给「发日志回来」用。两条通路别合并：
            // 跑基准不该往磁盘写东西。
            eprintln!("{line}");
            if e.settings.debug {
                crate::session::append_debug_log(&format!(
                    "t={} win={} {line}",
                    crate::chrono_like_now(),
                    e.recovery_slot,
                ));
            }
        }
        // 复现探针：`ANTHEIA_REPRO=1` 时逐帧记几何。
        //
        // 用来抓「按回车闪一下」这类**没有任何错误输出**的视觉回归：
        // 闪烁在数据上一定表现为某个量在一帧里跳变再跳回来。
        // 盯的就是这三个：折行数总和、总高、行位移动画条目数。
        if e.show_repro {
            eprintln!(
                "REPRO frame={} lines={} visual={} consistent={} total_h={:.2} offset={:.2} shift_lines={} measured={} rev={}",
                e.perf.frames,
                e.doc.line_count(),
                e.doc.visual_lines_total(),
                e.doc.wrap_state_consistent() as u8,
                e.doc.total_height(),
                -f32::from(e.scroll.offset().y),
                0usize,
                e.doc.measured_height_lines(),
                e.doc.revision(),
            );
        }
    }
}

/// 记下本帧光标位置并跑稳定性探针（STABILITY P0）。
pub(crate) fn track_caret(e: &mut Editor, rows: &[PaintedRow]) {
    let caret = e.caret_offset();
    if let Some(geom) = caret_geom(&rows, caret) {
        let p = geom.rect.origin;
        let lh = f32::from(geom.rect.size.height);
        e.caret_anim.set_target(f32::from(p.x), f32::from(p.y), lh);
        // ── 稳定性探针（STABILITY P0）──────────────────────
        // 光标没动、文档没改、视口没滚，光标在屏幕上却挪了位
        // = 内容在用户眼皮底下被推走了（异步媒体到位、折行
        // 校正锚错行……）。验收硬指标：这个计数恒为 0。
        let now = (
            e.doc.revision(),
            caret,
            f32::from(p.y),
            f32::from(e.scroll.offset().y),
        );
        if let Some((rev, head, y, off)) = e.stab_probe
            && rev == now.0
            && head == now.1
            && (off - now.3).abs() < 0.01
            && (y - now.2).abs() > 0.5
        {
            e.stab_shifts += 1;
            if e.settings.debug || e.scroll_trace {
                crate::session::append_debug_log(&format!(
                    "STAB t={} shift={:.1} line_y={:.1} rev={} total={}",
                    crate::chrono_like_now(),
                    now.2 - y,
                    now.2,
                    now.0,
                    e.stab_shifts,
                ));
            }
        }
        e.stab_probe = Some(now);
    }
}

// ─────────────────────────────────────────────────────────────
//  折行宽度
// ─────────────────────────────────────────────────────────────
