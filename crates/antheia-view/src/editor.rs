//! [`DocEditor`]：持有一篇文档的引擎，以及视口、光标动画、指针等视图状态。

use std::cell::RefCell;
use std::ops::Range;
use std::path::PathBuf;

use antheia_engine::{Engine, Key, Theme};

/// 版心：正文一栏最宽多少（逻辑像素）。约 45 个汉字，Typora 的默认版心。
pub const MAX_COLUMN: f32 = 760.0;
/// 正文区四周留白。
pub const PAD_X: f32 = 40.0;
/// 内容顶部留白。
pub const PAD_TOP: f32 = 56.0;
/// 内容底部留白：最后一行也能滚到视口中部（打字机式的余量）。
pub const PAD_BOTTOM_RATIO: f32 = 0.45;

/// 一篇文档的编辑器。
pub struct DocEditor {
    /// 文档引擎。
    pub engine: Engine,
    /// 配色。
    pub theme: Theme,
    /// 视图配色（光标、选区、勾选框）。
    pub palette: crate::palette::Palette,
    /// 正文字号。
    pub base: f32,
    /// 文件路径。
    pub path: Option<PathBuf>,
    /// 纵向滚动距离（≥0）。
    pub scroll_y: f32,
    /// 上一帧的区域（窗口坐标）。
    pub(crate) area: cpui::Rect,
    /// 上一帧内容坐标原点（正文左缘、内容顶部）的窗口坐标。
    pub(crate) origin: (f32, f32),
    pub(crate) viewport_h: f32,
    pub(crate) key: Key,
    /// 纵向移动的目标 x（内容坐标），横向动作后作废。
    pub(crate) goal_x: Option<f32>,
    /// 输入法组字所占的原文区间（组字期间组字串真的写进正文，提交或取消时替换）。
    pub ime: antheia_engine::Ime,
    /// 上一帧输入法正在组的字。
    pub(crate) preedit: String,
    /// 连击计数。
    pub(crate) clicks: crate::mouse::Clicks,
    /// 鼠标拖选的锚点。
    pub(crate) drag_anchor: Option<usize>,
    /// 按下的位置与是否已经拖动过：没挪开就不算拖选（点击后正文展开标记，同一点会落到别处）。
    pub(crate) drag_from: ((f32, f32), bool),
    /// 下一帧把光标滚进视口。
    pub(crate) follow: bool,
    /// 光标的动画与明灭。
    pub(crate) caret: crate::caret::CaretAnim,
    /// 编辑器是否有键盘焦点。
    pub(crate) focused: bool,
    /// 下一帧要拿焦点。
    pub(crate) want_focus: bool,
    /// 外壳开着模态框（确认框、插入链接）：按键与文字都不归正文，留给外壳。
    pub modal: bool,
    /// 正文被盖住（欢迎页）：仍收键盘，但不画光标。
    pub covered: bool,
    /// 编辑器不自己处理、直接交给外壳的组合键（用户改过的快捷键）。
    pub passthrough: Vec<cpui::Shortcut>,
    /// 滚轮的平滑滚动：目标位置、上一帧的时刻、上一帧写下的位置（别处改了滚动位置就作废）。
    pub(crate) glide: Option<(f32, std::time::Instant, f32)>,
    /// 正文右侧的悬浮滚动条。
    pub(crate) bar: crate::scrollbar::Bar,
    /// 上次保存时的代次。
    pub(crate) saved_gen: u64,
    /// 正文统计缓存，正文变更与选区变更分别失效。
    pub(crate) stats_cache: RefCell<Option<crate::blocks::StatsCache>>,
    /// 已解码的图片。
    pub(crate) images: crate::images::ImageStore,
    /// 查找命中的高亮。
    pub(crate) highlights: Vec<Range<usize>>,
    /// 键入辅助（自动配对、智能标点）。
    pub typing: antheia_engine::Typing,
    /// 图片裁剪中。
    pub(crate) crop: Option<crate::crop::Crop>,
    /// 正在拖动的表格滚动条。
    pub(crate) table_drag: Option<crate::pointer::TableDrag>,
    /// 指针所在的表格滚动条（块、序号）。
    pub(crate) table_hover: Option<(usize, usize)>,
    /// 中键自动滚动。
    pub(crate) auto_scroll: Option<crate::pointer::AutoScroll>,
    /// 指针下的链接：网址与指针的窗口坐标。外壳据此画提示框。
    pub link_hover: Option<(String, f32, f32)>,
    /// Ctrl+点击的链接，等外壳取走（确认后打开）。
    pub link_request: Option<String>,
    /// 右键按下的位置（窗口坐标），等外壳取走弹菜单。
    pub context_request: Option<(f32, f32)>,
    /// 粘贴请求（Ctrl+V），等外壳按剪贴板内容（图片、网页、表格）取走处理。
    pub paste_request: bool,
    /// 后台任务做完时叫醒界面。
    pub waker: Option<cpui::Waker>,
    /// 绘制版本：画面上任何东西变了就加一，cpui 据此决定要不要重画这一块。
    pub(crate) revision: u64,
    /// 还有动画在走，需要下一帧。
    pub(crate) animating: bool,
    /// 只动了原地绘制的部分（光标呼吸、滚动条变粗）的版本。
    pub(crate) visual: u64,
    /// 上次真正画出来时的版本、滚动位置与区域：只有滚动变了就整块搬移像素。
    pub(crate) painted: Option<(u64, f32, cpui::Rect)>,
    /// 上次画的光标（窗口坐标）。
    pub(crate) caret_drawn: Option<cpui::Rect>,
}

impl DocEditor {
    /// 打开 `text`。
    pub fn new(text: &str, path: Option<PathBuf>) -> Self {
        DocEditor {
            engine: Engine::new(text, path.clone()),
            theme: crate::palette::light().0,
            palette: crate::palette::light().1,
            base: 16.0,
            path,
            scroll_y: 0.0,
            area: cpui::Rect::new(0.0, 0.0, 0.0, 0.0),
            origin: (0.0, 0.0),
            viewport_h: 0.0,
            key: Key::default(),
            goal_x: None,
            ime: Default::default(),
            preedit: String::new(),
            clicks: Default::default(),
            drag_anchor: None,
            drag_from: ((0.0, 0.0), false),
            follow: false,
            caret: crate::caret::CaretAnim::default(),
            focused: false,
            want_focus: false,
            modal: false,
            covered: false,
            passthrough: Vec::new(),
            glide: None,
            bar: Default::default(),
            saved_gen: 0,
            stats_cache: RefCell::new(None),
            images: Default::default(),
            highlights: Vec::new(),
            typing: antheia_engine::Typing { auto_pair: true, smart_punct: false },
            crop: None,
            table_drag: None,
            table_hover: None,
            auto_scroll: None,
            link_hover: None,
            link_request: None,
            context_request: None,
            paste_request: false,
            waker: None,
            revision: 0,
            animating: false,
            visual: 0,
            painted: None,
            caret_drawn: None,
        }
    }

    /// 让编辑器在下一帧获得焦点。
    pub fn focus(&mut self) {
        self.want_focus = true;
    }

    /// 编辑器是否有键盘焦点。
    pub fn is_focused(&self) -> bool {
        self.focused
    }

    /// 改动或移动后：下一帧光标进视口，横向动作作废目标列。
    pub(crate) fn touched(&mut self, keep_goal: bool) {
        if !keep_goal {
            self.goal_x = None;
        }
        self.follow = true;
        self.caret.poke();
        self.ime.forget();
        self.revision += 1;
    }

    /// 换主题（亮 / 暗 / 用户覆盖）：整篇重排一次。
    pub fn set_theme(&mut self, t: &antheia_theme::Theme) {
        let (theme, palette) = crate::palette::from_theme(t);
        self.theme = theme;
        self.palette = palette;
        self.key.theme += 1;
        self.revision += 1;
    }

    /// 字体换了：整篇重排一次。
    pub fn fonts_changed(&mut self) {
        self.key.theme += 1;
        self.revision += 1;
    }
}
