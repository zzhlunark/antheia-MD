//! 提示条（Toast）与性能统计（Perf）的数据类型。

use super::*;

/// 一条瞬态提示（toast）的内容。
///
/// 只存「显示什么」，不存位置 —— 位置由 `render_toast` 统一决定
/// （标题栏下方居中）。这样调用方不用管排版。
#[derive(Clone, Debug)]
pub struct Toast {
    /// 提示正文。`SharedString` 而不是 `&'static str`：
    /// 有时要把失败原因（io error 的 message）一起带上。
    pub text: SharedString,
    /// 严重度。决定左边那条竖条的颜色，也决定是否自动消失：
    /// **错误要用户主动关**（不然没看见就没了），普通提示 2 秒后自己走。
    pub kind: ToastKind,
    /// 可点的动作（目前只有更新提示的「前往下载」）。
    /// 有动作的 toast **不自动消失** —— 2 秒的 Info 还没等用户看清
    /// 就没了，更别说点。动作是 toast 里的一个独立子元素，
    /// 正文区域依旧不吃鼠标事件（见 `render_toast` 的注释）。
    pub action: Option<ToastAction>,
}

/// toast 上可点的动作。
#[derive(Clone, Debug)]
pub struct ToastAction {
    pub label: SharedString,
    pub kind: ToastActionKind,
}

#[derive(Clone, Debug, PartialEq)]
pub enum ToastActionKind {
    /// 交给系统打开（`opener::open_external`），不自动消失。
    OpenUrl(SharedString),
    /// 写回刚删除的文件（`Editor::last_deleted`），与普通提示一样会自己走。
    RestoreDeleted,
}

/// toast 的四种严重度。决定前导图标（info / circle-check / triangle-alert /
/// circle-x）与其颜色，也决定是否自动消失。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToastKind {
    /// 普通反馈：切了模式、切了主题。2 秒后自动消失。
    Info,
    /// 成功：保存成功。比 Info 短一点，1.6 秒。
    Success,
    /// 提醒：这次没做成，但不是错误（先选中文字、先保存再关闭）。3 秒。
    Warning,
    /// 失败：保存失败、导出失败。**不自动消失**，等用户关或重试。
    Error,
}

impl ToastKind {
    /// 自动消失的时长。`None` = 不自动消失（错误）。
    pub fn auto_dismiss(self) -> Option<std::time::Duration> {
        match self {
            ToastKind::Info => Some(std::time::Duration::from_millis(2000)),
            ToastKind::Success => Some(std::time::Duration::from_millis(1600)),
            ToastKind::Warning => Some(std::time::Duration::from_millis(3000)),
            ToastKind::Error => None,
        }
    }
}

/// 性能探针。旧项目的一条纪律：「没量过的数字不许写进结论」。
#[derive(Default, Clone, Copy, Debug)]
pub struct Perf {
    /// 已绘制的帧数
    pub frames: u64,
    pub frame_us: u128,
    pub layout_us: u128,
    pub parse_us: u128,
    pub plan_us: u128,
    pub reindex_us: u128,
    /// 「输入 → 呈现」延迟：从编辑进入 after_edit 到绘制该编辑的那一帧
    /// 收口。0 = 本帧没有待呈现的编辑。含 GPUI 调度，是用户可感知延迟
    /// 的下界近似。
    pub input_paint_us: u128,
    pub shape_cache_hit_rate: f32,
    /// PERF-09：shape 缓存的完整统计（命中/未命中/淘汰/驻留）。
    /// `shape_cache_hit_rate` 是它的派生值，留着是因为 PERF 行契约里
    /// `cache_pct=` 字段被 `scripts/bench_stat.py` 消费，不能改。
    pub shape_cache: crate::cache_stats::CacheStats,
    pub visible_lines: usize,
    pub total_lines: usize,
}

impl Perf {
    pub fn report(&self) -> String {
        format!(
            "frame={}µs layout={}µs lines={}/{} cache={:.0}%",
            self.frame_us,
            self.layout_us,
            self.visible_lines,
            self.total_lines,
            self.shape_cache_hit_rate * 100.0,
        )
    }

    /// PERF-09：四个缓存的一行汇总（角标第三行用）。
    ///
    /// 只读各自的 `CacheStats`，不触发任何计算 —— 每帧调用的开销是
    /// 四次字符串拼接，且只在开发者角标可见时才调。
    pub fn cache_summary(&self, syntax: &crate::cache_stats::CacheStats, math: &crate::cache_stats::CacheStats, media: &crate::cache_stats::CacheStats) -> String {
        format!(
            "{} | {} | {} | {}",
            self.shape_cache.summary("shape"),
            syntax.summary("syntax"),
            math.summary("math"),
            media.summary("media"),
        )
    }
}
