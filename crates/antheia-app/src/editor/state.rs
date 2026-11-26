//! `Editor` 结构体：编辑器的全部状态字段。

use super::*;

pub struct Editor {
    pub doc: Document,
    pub theme: Theme,
    /// 换主题时自增。进 shape 缓存键。
    pub theme_epoch: u32,
    /// 主题过渡动画：`Some((起始主题, 目标主题, 剩余帧数))`。
    ///
    /// ⚠️ 两条铁律，都是踩过坑的：
    /// 1. **目标必须单独存**。只存起始主题、拿「当前的 self.theme」当
    ///    目标的话，self.theme 每帧被混合值覆盖，目标每帧退回旧主题，
    ///    数学上必然收敛回旧主题 —— 「主题根本切不过去」。
    /// 2. **按帧数驱动，不用挂钟**。`Instant::elapsed` 在测试执行器的
    ///    虚拟时钟下永远 ≈ 0，动画永远到不了终点；生产上挂钟也受掉帧
    ///    影响。14 帧 × 16ms ≈ 220ms，帧数在两种环境里都确定。
    /// 帧由 `ensure_theme_anim` 的 ticker 排（render 里 notify 不生效），
    /// 播完即清。
    pub(crate) theme_anim: Option<(Theme, Theme, u32)>,
    /// 平滑滚动的目标偏移（内容坐标）。`Some` = 动画在跑。
    ///
    /// **只由跳转类动作设置**（大纲、搜索命中、快速打开）——
    /// 光标跟随与用户滚轮一律直接落位，见 `scroll::animate_scroll_to`
    /// 上面那张表。目标变了只改这个数字，动画不重启。
    pub(crate) scroll_target: Option<f32>,
    /// 滚动动画的帧驱动。
    pub(crate) scroll_anim_task: Option<gpui::Task<()>>,
    /// 动画上一帧写到 `scroll` 里的值。
    ///
    /// 用来**识别用户自己滚动**：滚轮/拖动由 gpui 在 `ScrollHandle`
    /// 内部处理，我们没有事件入口；但如果这一帧读到的 offset 与我们
    /// 上一帧写进去的不一致，就说明有别人动了它 —— 那就是用户。
    /// 此时必须立刻停掉动画（否则动画会把用户拖回去）。
    pub(crate) scroll_anim_last: Option<f32>,
    /// 字数统计缓存（后台 300ms 去抖计算）。`None` = 还没算出来。
    pub word_stats: Option<crate::word_stats::WordStats>,
    pub(crate) word_stats_task: Option<gpui::Task<()>>,
    /// 打字机模式：光标所在行保持视口垂直居中。
    pub typewriter: bool,
    /// 专注模式：非当前段落淡化。
    pub focus_mode: bool,
    /// 自动配对（敲 `(` 补 `)`）与智能引号（直引号转弯引号）。
    ///
    /// 做成可关：写代码的人常常不希望 `(` 自动闭合，而 Markdown 里的
    /// `*` 自动配对也可能与用户的输入习惯打架。默认**开** —— 这是
    /// Typora / Obsidian 的默认行为。
    pub auto_pair: bool,
    /// 按住退格键越删越快。可关（见 `backspace_rush` 模块）。
    pub backspace_rush_on: bool,
    /// 连按计数器。只在按键事件里读写，不需要定时器。
    pub backspace_rush: crate::backspace_rush::BackspaceRush,
    /// 当前操作提示；错误须主动关闭。
    ///
    /// ## 动效
    ///
    /// 进场 `fast` 淡入 + 上滑；离场见 `toast_leaving`。
    /// 两段都是 `with_animation`，没有自己的 ticker —— render 期间
    /// 不 notify（那不会排下一帧）。
    pub(crate) toast: Option<Toast>,
    /// 刚离场、正在播 `micro` 淡出的那条。只供绘制：逻辑上 toast 已经没了。
    pub(crate) toast_leaving: Option<Toast>,
    pub(crate) toast_leave_task: Option<gpui::Task<()>>,
    /// toast 的自动消失定时器。重新触发时先 `drop` 旧的再 spawn，
    /// 所以「连续切模式」只会看到一条、且倒计时从头算。
    pub(crate) toast_task: Option<gpui::Task<()>>,
    /// 被 Error 暂时挡住的提示（BACKLOG P3）：Error 不自动消失，
    /// 期间到达的 Info/Success 在这里排队，Error 被关掉后顶上来。
    /// 只有一个槽 —— 连续多条排队时，用户关心的总是最新那条。
    pub(crate) queued_toast: Option<Toast>,
    /// 动画的帧驱动。**不能在 render 里 notify**：render 期间的 notify
    /// 不会排下一帧，动画会停在 t≈0 —— 症状就是「主题根本切不过去」。
    /// 与光标闪烁同一套办法：spawn 一个 16ms 的 ticker，只负责排帧。
    pub(crate) theme_anim_task: Option<gpui::Task<()>>,
    pub fonts: Fonts,
    pub focus: FocusHandle,
    /// 侧栏的键盘焦点（BACKLOG S3）。
    ///
    /// 全 App 原本只有两个 `FocusHandle`（正文、文本框），侧栏没有 ——
    /// 于是文件列表 / 大纲 / 搜索结果全部**鼠标专用**。
    pub sidebar_focus: FocusHandle,
    /// 侧栏列表里选中的行（`None` = 还没用键盘选过）。
    ///
    /// 只保留一份：切 tab 时重置。每个 tab 各自记一份选中下标
    /// 听起来更“保存现场”，但用户实际感受到的是“光标在哪”，
    /// 而列表长度随内容变化，保留旧下标反而容易越界。
    pub sidebar_cursor: Option<usize>,
    pub scroll: ScrollHandle,
    /// Keeps the current viewport valid while an edit shortens content at the bottom.
    pub(crate) scroll_extent_compensation: f32,
    /// 侧栏列表的虚拟滚动句柄（uniform_list 专用，支持按行号滚动）
    pub sidebar_scroll: gpui::UniformListScrollHandle,
    /// Split 视图左侧源码窗格的独立滚动位置（虚拟列表）
    pub source_scroll: gpui::UniformListScrollHandle,
    pub view_mode: ViewMode,
    pub path: Option<PathBuf>,
    pub encoding: antheia_io::Encoding,
    /// 打开时检测到的行尾，保存时原样还原；内存里的文本始终是 LF。
    pub eol: antheia_io::Eol,
    pub document_epoch: u64,
    pub search: crate::search_panel::SearchPanel,
    /// Ctrl+K 命令面板：所有命令与设置项的统一入口
    pub palette: crate::command_palette::CommandPalette,
    pub media: crate::media::MediaState,
    pub syntax: crate::syntax::SyntaxState,
    pub inline_math: crate::inline_math::InlineMathState,
    pub(crate) pending_file_action: Option<FileAction>,
    /// 关标签时用户选了「保存」：存盘成功后要关掉的那个标签下标。
    ///
    /// 保存是异步的（写盘 + fsync 在后台），不能「调完 save 就关」——
    /// 那会在写盘完成前把文档实体丢掉。所以记下目标，由保存成功的
    /// 回调（`files.rs` 里 `pending_close_tab.take()`）收尾。
    pub(crate) pending_close_tab: Option<usize>,
    /// 关窗口时选了「保存全部」：待保存的标签队列。
    ///
    /// 保存是异步的，一次只能存一个标签（文档实体只在活动标签上）。
    /// 这里记着剩下还要存谁，每存完一个由回调取下一个。
    pub(crate) pending_save_queue: Vec<usize>,
    /// 关窗口时选了「保存全部」：全部存完后要关的那个窗口。
    pub(crate) pending_close_window: Option<gpui::AnyWindowHandle>,
    pub(crate) file_prompt: bool,
    /// 设置面板是否打开（Ctrl+,）
    /// 崩溃恢复的槽位（BACKLOG A3）。每个编辑器一份快照，
    /// 不再共用一个 recovery.json 互相覆盖。
    pub(crate) recovery_slot: usize,
    pub(crate) show_settings: bool,
    /// 浮层（设置面板 / 字体选择器）与 Tab 栏的进场动画序号。render
    /// 每帧比对「从关到开 / 从无到有 / 活动标签变化」，变化那一刻 +1
    /// —— 动画 id 变一次，进场动画从头重放一次；保持开着则 id 不变，
    /// 动画停在终点（`with_animation` 的 id 语义，与分段控件同源）。
    pub(crate) settings_presence: crate::motion::Presence,
    /// 设置页的分类、搜索框、选中行与滚动（见 `settings`）。
    pub(crate) settings_page: settings::SettingsPage,
    pub(crate) font_picker_presence: crate::motion::Presence,
    pub(crate) palette_presence: crate::motion::Presence,
    pub(crate) search_presence: crate::motion::Presence,
    pub(crate) overflow_presence: crate::motion::Presence,
    pub(crate) tabbar_enter_seq: u32,
    pub(crate) tabbar_was_visible: bool,
    /// 标签进出场（`fast`）：刚开的那个标签的下标与时刻；刚关掉的那个
    /// 标签的位置、名字与时刻（只画一个收窄淡出的残影）。
    pub(crate) tab_enter: Option<(usize, std::time::Instant)>,
    pub(crate) tab_leave: Option<(usize, SharedString, std::time::Instant)>,
    pub(crate) tab_count_seen: usize,
    /// 上一帧各标签（含残影）的屏幕矩形，活动下划线按它滑动。
    pub(crate) tab_bounds: Vec<Bounds<Pixels>>,
    pub(crate) tab_indicator_x: crate::motion::Tween,
    pub(crate) tab_indicator_w: crate::motion::Tween,
    /// 统计卡（点字数区弹出；点外面或 Esc 收起）。
    pub(crate) show_stats: bool,
    /// 统计卡退场动画进行中（100ms 后摘掉）。
    pub(crate) stats_closing: bool,
    /// 每次打开 +1：动画 id 随之变化，再开从头播进场。
    pub(crate) stats_seq: u32,
    /// 点击字数区时的指针位置：统计卡挂在它下方。
    pub(crate) stats_anchor: gpui::Point<gpui::Pixels>,
    pub(crate) stats_close_task: Option<gpui::Task<()>>,
    /// 「已选 N 字」的缓存：（选区, 文档 revision, 字数）。
    pub(crate) selection_chars: Option<(Range<usize>, u64, usize)>,
    /// PERF-02：**最近一次编辑**进入 `after_edit` 的时刻。绘制该编辑的
    /// 那一帧收口时算出「输入 → 呈现」延迟并清空 —— 挂钟一次比较，
    /// 每帧成本可忽略。`None` = 没有待呈现的编辑。
    pub(crate) last_edit_instant: Option<std::time::Instant>,
    /// 测试专用：捕获到非零延迟的次数（帧竞态下无法事后读一闪的值）。
    #[cfg(test)]
    pub(crate) latency_capture_count: u32,
    /// 设置面板「字体」行的选择器（打开时 Some）。列表是系统真实存在的
    /// 族名，点选即生效 = 重建 Fonts + epoch 自增作废全部 shape 缓存。
    /// 实现见 `crate::font_picker`。
    pub(crate) font_picker: Option<crate::font_picker::FontPicker>,
    pub(crate) pending_font_focus: bool,
    /// 表格网格选择器是否展开（格式工具栏的表格按钮）
    pub(crate) table_grid_open: bool,
    /// 网格里当前悬停的 (行, 列)，0-based。`None` = 没停在任何格子上。
    pub(crate) table_grid_hover: Option<(usize, usize)>,
    /// 中键拖动滚动：按下时的 (鼠标 y, 当时的滚动偏移)。
    ///
    /// `Some` = 正在拖。中键拖拽是 CAD / 浏览器 / 编辑器里的通用手势，
    /// 用户明确提到「按下鼠标中键滑动也没有」。
    pub(crate) pan_drag: Option<(f32, f32)>,
    /// 自绘滚动条的滑块拖动状态。`Some` = 正在拖滑块。
    ///
    /// 存的是「按下瞬间鼠标到滑块顶部的距离」—— 拖动时保持这个偏移，
    /// 滑块才不会被瞬间吸到鼠标中心（那是「一跳一跳」的常见原因）。
    ///
    /// ## 为什么自己画滚动条
    ///
    /// gpui 0.2.2 **没有可拖动的滚动条实现**：`scrollbar_width` 只是
    /// 给滚动条**预留布局空间**的一个样式属性，全仓库搜不到任何绘制或
    /// 拖拽逻辑。用户反复报「滚动条拖不动」，根因是那里根本没有可以
    /// 拖动的东西 —— 不是我们的处理器挡住了它。
    ///
    /// 自绘之后拖动、悬停高亮、点击轨道跳转全都是我们自己的代码，
    /// 行为完全可控。
    pub(crate) scrollbar_drag: Option<f32>,
    /// 图片拖拽改尺寸：`(块下标, 按下时的鼠标 x, 当时的宽度占比 0..1)`。
    ///
    /// 只认**右下角的一个手柄**（Typora 是四角 + 四边，八个）。一个手柄
    /// 已经能表达「拖大拖小」，八个手柄的代码量是八倍而体验提升有限 ——
    /// 真需要等比/锁定比例再加。
    pub(crate) image_resize: Option<(usize, f32, f32)>,
    /// 图片裁剪模式（F-07）。`None` = 没在裁。
    ///
    /// 进入方式：格式工具栏「裁剪」按钮（光标在本地图片块内时出现）。
    /// 裁剪框存**图片原始像素**坐标（窗口坐标会随滚动/缩放漂移）；
    /// `view` 由绘制阶段每帧记录，供遮罩与命中换算。
    /// 应用时**另存**为新文件（原图不动，文档引用改过去，可撤销）。
    pub(crate) image_crop: Option<crate::image_crop::CropState>,
    /// 链接就地编辑浮层：`(被编辑 span 的源码区间, 当前草稿)`。
    ///
    /// `None` = 关着。Ctrl+点击链接、或在链接上按 Enter 打开。
    /// 这里**不引入 TextField Entity**：它是个独立组件，跨浮层共享
    /// 光标/焦点会很麻烦，而这个草稿只有一个字符串。
    pub(crate) link_popup: Option<(std::ops::Range<usize>, String)>,
    /// 鼠标悬停着的链接（源码区间）与提示出现的位置（悬停开始时的指针，
    /// 窗口坐标）。只用来画「Alt+点击打开」的提示，见 `update_link_hover`。
    pub(crate) link_hover: Option<(std::ops::Range<usize>, Point<Pixels>)>,
    /// 一份文档都没开：启动时的白纸、关掉最后一个标签后留下的白纸。
    /// 只有这时才显示欢迎页（见 [`Self::welcome_visible`]）。新建 / 打开 /
    /// 新标签 / 在白纸上开始输入都会把它清掉 —— 之后哪怕文档是空的，
    /// 也是「一张正在写的纸」，给光标和占位提示，不给欢迎页。
    pub(crate) no_document: bool,
    /// 鼠标是否悬停在滚动条上（用来决定滑块的不透明度）。
    pub(crate) scrollbar_hover: bool,
    pub(super) file_rename: Option<files::FileRename>,
    /// 侧栏文件行上一次单击：（路径, 时刻）。慢双击（选中行上隔 ≥500ms 再点一下）进重命名。
    pub(crate) sidebar_last_click: Option<(PathBuf, std::time::Instant)>,
    /// 最近一次删除的文件快照，供提示条「撤销」写回。
    pub(crate) last_deleted: Option<files::DeletedFile>,
    pub dirty: bool,
    /// 距上次编辑过去了多久（ms）—— 自动保存的静默计时
    pub since_edit_ms: u64,
    /// 自动保存是否开启（先开着，但要有可见开关）
    pub autosave: bool,
    /// 上次保存是否失败，标题栏要显示出来
    pub save_error: Option<String>,
    /// 后台正在写盘。写盘期间不再发起第二次写。
    pub saving: bool,
    /// 自动保存定时器是否已启动
    pub(crate) autosave_task: Option<gpui::Task<()>>,
    pub perf: Perf,
    pub show_perf: bool,
    /// 复现探针：逐帧打印几何（`ANTHEIA_REPRO=1`）。
    ///
    /// 与 `show_perf` 分开：`show_perf` 是给 `scripts/bench.sh` 统计分位数用
    /// 的稳定口径，`show_repro` 是排查视觉回归时临时打开的「几何快照」，
    /// 字段随时会变。
    pub show_repro: bool,
    /// 滚动溯源（`ANTHEIA_SCROLL_TRACE=1`）：每次滚动写入都落一行日志。
    /// 真机排查「回车/退格后视口跳一截」用 —— 无头测试的桩字体度量与
    /// 真机不同，那边的复现不等于真机行为，只有这条日志能回答
    /// 「真机上是谁在滚、滚了多少、为什么」。stderr 即时看，
    /// debug.log 落盘给「发日志回来」（8MB 轮转）。
    pub scroll_trace: bool,
    /// 编辑之后，滚动跟随推迟到本帧折行数上报、行几何更新之后。
    ///
    /// 为什么：折行数只有 app 层排完字才知道。在折行数修正之前，文档几何
    /// 是错的（`line_visual` 还是旧块的旧值）。而 `scroll_caret_into_view`
    /// 此刻算出来的滚动目标是噪声。等下一帧绘制把真实折行数
    /// 上报、几何修正之后再算，才是准的。
    ///
    /// 这就是「按回车文字上下跳一下再回来」的根源：先按错几何滚了一下，
    /// 几何修正后画面又弹回去。
    pub(crate) scroll_follow_pending: bool,

    // ── 上一帧的几何，供命中测试 ────────────────────────
    pub rows: Vec<PaintedRow>,
    /// 表格列宽拖拽的**命中条**（每条可见列边界一个 6px 的 hitbox）。
    /// 由 `DocView` 在 prepaint 用上一帧行几何插入、paint 阶段声明成
    /// ResizeColumn 光标 —— gpui 规定 `set_window_cursor_style` 只能在
    /// 绘制期调用，事件期调用在 debug-assertions 下直接 panic
    /// （release 也保留断言），真机「点开表格一动鼠标就闪退」就是它。
    pub resize_strips: Vec<gpui::Hitbox>,
    pub viewport: gpui::Size<Pixels>,
    /// 内容区在窗口里的原点。绘制时由 DocView 写入。
    pub content_origin: Point<Pixels>,
    pub content_width: f32,
    /// 内容区左边界（窗口坐标）
    pub content_left: f32,
    /// 内容区**宽度**（扣掉侧栏之后）。
    /// 折行宽度与 DocView 报给布局的宽度都用它，不能用窗口宽度。
    pub content_area_width: f32,
    /// **滚动容器的可见高度**。之前错用了内容盒高度（整篇文档那么高），
    /// 于是「光标是否在视口内」永远为真，滚动跟随形同虚设。
    pub viewport_height: f32,
    /// **整个窗口的宽度**（逻辑像素，含侧栏）。第二栏（format_bar）
    /// 是横跨整窗的，它的按钮容量必须按**窗口宽**算 —— `self.viewport`
    /// 是 DocView（正文栏）的 bounds，**已经扣过侧栏**，再拿去减侧栏
    /// 就会双重扣减，早先就是这里算出「每行只放 3~4 个按钮」。
    pub window_width: f32,
    /// 第二栏省略号的**弹层菜单**状态。收起态永远一行（用户定的铁律），
    /// 放不下的按钮收进省略号；点它弹出**列表菜单**（图标 + 名称）——
    /// 不展开顶栏（用户明确否了展开方案：顶栏本来就只该有一行）。
    pub overflow_menu_open: bool,
    /// 弹层锚点：点下省略号那一刻的指针位置（窗口坐标），弹层从
    /// 按钮正下方展开。
    pub overflow_menu_pos: gpui::Point<Pixels>,
    /// 本帧算出的**被收起按钮**清单（图标 + 名称 + 动作）。
    /// `render_format_bar` 每帧写入，弹层在顶层渲染、拿不到构建现场
    /// 的闭包，只能走这条"寄存"通道。空了就顺带把弹层关掉。
    pub overflow_menu: Vec<crate::format_bar::OverflowEntry>,
    /// 右键菜单（`crate::context_menu`）。`Some` 期间含退场动画那 100ms。
    pub(crate) context_menu: Option<crate::context_menu::ContextMenu>,
    pub(crate) context_menu_seq: u32,
    pub(crate) context_menu_task: Option<gpui::Task<()>>,
    /// 悬停在表格边缘时的「＋」插入点（见 `table_insert_hint_at`）。
    pub(crate) table_insert_hint: Option<table_ops::TableInsertHint>,
    /// 启动后需要主动抢一次焦点，否则第一次按键没人接收
    pub pending_focus: bool,
    /// `ANTHEIA_SCROLL` / `ANTHEIA_CARET` 只在第一帧生效
    pub(crate) scroll_applied: bool,
    pub(crate) caret_applied: bool,
    /// 距离上次打字/移动光标过去了多久。
    /// 编辑之后要等一会儿才恢复闪烁，否则打字时光标一直在闪，很晃眼。
    /// 是否已经安排过闪烁定时器
    pub(crate) blink_task: Option<gpui::Task<()>>,
    pub(crate) blink_last: std::time::Instant,
    /// 当前这只定时器是不是「长睡」（纯明灭阶段，间隔可能上百毫秒）。
    ///
    /// 长睡的那只**允许**被 `wake_caret_animation` 打断重排：它睡下去就没法
    /// 被叫醒，用户在这段睡眠里打字会明显顿住。短睡（追赶阶段，≤16ms）
    /// 打断只会丢掉正在处理的句柄、把动画链弄断，所以短睡一律不打断。
    pub(crate) blink_long_sleep: bool,
    /// 侧栏是否展开
    pub sidebar: bool,
    /// 侧栏宽度（逻辑像素）。拖动右边缘改，夹在 `SIDEBAR_W_MIN..=SIDEBAR_W_MAX`。
    ///
    /// **它是排版输入的一部分**：内容区宽度 = 窗口宽 - 它（见 `render`
    /// 开头的 `area_w`），改了不重新排版就会「侧栏变宽了但文字还按旧宽度
    /// 折行」。所以拖拽过程里每变一次都要走排版（`render` 里的
    /// `content_width` 同步那段负责），不能只在松手时写一次。
    pub sidebar_w: f32,
    /// 正在拖侧栏边缘时的锚点；`None` = 没在拖。
    pub(crate) sidebar_resize: Option<SidebarResize>,
    /// 侧栏当前显示哪一栏
    pub sidebar_tab: SidebarTab,
    /// 侧栏展开程度（0 收起 … 1 展开），展开 `base`、收起 `fast`，中途
    /// 反向从当前位置接续。
    ///
    /// **动画期间布局不动，播完一次性提交**（`sidebar_layout_open`）：
    /// 面板在裁剪框里滑动（展开时是浮在正文上的覆盖层，收起时留在原槽位
    /// 里滑出），正文整体按 `doc_shift_x` 做纯绘制平移 —— 平移量取宽度
    /// 变化的一半，正好是居中的正文栏在新布局里的位置，所以提交那一帧
    /// 文字落在它已经画着的地方，不跳。全程不做宽度插值、不逐帧重排。
    pub(crate) sidebar_reveal: crate::motion::Tween,
    /// 本帧采样的展开程度与「收起动画还在播」（render 开头算一次，
    /// 宽度与面板读同一个值）。
    pub(crate) sidebar_t: f32,
    pub(crate) sidebar_leaving: bool,
    /// 布局里侧栏占不占槽位。只在动画静止时跟上 `sidebar`，动画期间保持
    /// 起播前的值（中途反向也不变），内容区宽度只读它。
    pub(crate) sidebar_layout_open: bool,
    /// 正文的纯绘制水平平移（px）：`(t - 布局) × 槽宽 / 2`，静止时为 0。
    /// `DocView` 把它加到元素原点上 —— `row_boxes` 拿到的就是平移后的
    /// 原点，绘制、光标、命中测试仍然同读一份几何。
    pub(crate) doc_shift_x: f32,
    /// 分页下划线的位置（分段下标，插值中为小数）。
    pub(crate) sidebar_seg: crate::motion::Tween,
    /// 同目录下的 markdown 文件
    pub files: Vec<PathBuf>,
    /// 打开的文件夹（BACKLOG S6）。`None` = 没打开，
    /// 侧栏只列当前文档同目录（原来的行为）。
    ///
    /// 有它之后，`files` 里存的是**相对这个根的路径**；
    /// 展开成树时只需按 `/` 切分，不用反复剥前缀。
    pub workspace_root: Option<PathBuf>,
    /// 文件树里被折叠的目录（相对根的路径）。
    pub collapsed_dirs: std::collections::HashSet<PathBuf>,
    /// 标签页（BACKLOG S5）。
    ///
    /// **包含当前活动标签**，但活动那个的快照字段是**陈旧的** ——
    /// 真值在 `Editor` 自己身上（`doc`/`path`/…）。
    /// 这样标签条下标与数组下标永远一致，不用维护“少一个元素”的映射。
    /// 切换时只有两步：先把当前状态写回 `tabs[active]`，再从目标标签读出。
    pub(crate) tabs: Vec<crate::editor::tabs::Tab>,
    /// 当前活动标签在 `tabs` 里的下标。`tabs` 为空时无意义。
    pub active_tab: usize,
    /// 当前文档的大纲（标题列表）
    pub outline: Vec<OutlineItem>,
    /// 大纲里**当前这一节**的下标（`outline` 的下标，不是块下标）。
    ///
    /// 由 `update_active_outline` 每帧渲染前按**视口上部 1/3 线**算出来
    /// （与跳转锚点同源），光标跳到大纲某节后另有钉住的规则，见那边的注释。
    ///
    /// 不存进 `OutlineItem` 是因为它每帧都变，而 `outline` 只在内容变化时重建。
    pub active_outline: Option<usize>,
    /// 大纲跳转**钉住**的节：`(标题块源码偏移, 跳转落点的滚动偏移)`。
    ///
    /// 文档顶部/底部滚不动时，标题到不了 1/3 线，探针会落到邻节 ——
    /// 表现为「点第 1 节，侧栏高亮第 3 节」。在落点没被其他滚动/换文档
    /// 破坏之前，以被点的那一节为准。见 `update_active_outline`。
    ///
    /// 存源码偏移而不是大纲下标：编辑可能在大纲里插入/删除标题，下标会
    /// 指向别的节；偏移对不上就自动失效，宁可回退探针也不高亮错节。
    pub(crate) outline_pin: Option<(usize, f32)>,
    /// 侧栏大纲上一次被自动滚到的**可见行号**。
    ///
    /// 侧栏每帧渲染时都会调 `scroll_to_item`，而早先那是无条件
    /// `ScrollStrategy::Top` —— 于是用户自己拖动大纲、或者只是滚动正文，
    /// 侧栏每帧都被拽回「当前节对齐到顶部」，表现为大纲根本滚不动
    /// （BACKLOG U2）。只在目标真的变了时才滚。
    pub last_outline_scroll: Option<usize>,

    /// 已折叠的大纲标题下标。双击标题切换，子标题在侧栏中隐藏。
    pub collapsed_outline: HashSet<usize>,
    /// 刚折叠 / 展开的那一项与时刻：箭头转 90°、新露出的子项淡入下落（`fast`）。
    pub(crate) outline_fold: Option<(usize, std::time::Instant)>,
    pub(crate) dir_fold: Option<(PathBuf, std::time::Instant)>,
    /// 已折叠的提示块顶层块下标。
    pub collapsed_callouts: HashSet<usize>,
    /// 提示块折叠动效：`(块下标, 是否展开, 起始时刻)`。只画一层与块同色的
    /// 遮罩（`callout_fold_veil`），不碰 `row_boxes` 几何。
    pub(crate) callout_fold: Option<(usize, bool, std::time::Instant)>,
    pub(crate) callout_fold_task: Option<gpui::Task<()>>,
    /// 表格列宽缓存：`块下标 → (排版代数, 列宽)`
    ///
    /// 列宽要跨整张表统一量，不看全表就会在滚动时跳动；但每帧重量一遍
    /// 又太浪费，所以按**排版代数**缓存 —— 只有文档真的重排过才重算。
    pub(crate) table_cols: std::collections::HashMap<crate::doc_view::TableCacheKey, Vec<f32>>,
    /// 宽表的水平滚动量（`BlockId → 像素`）。**会话内状态**，不持久化：
    /// 列宽才是用户刻意调的（跟文件走），滚到哪只是浏览位置。
    /// 写入只在滚轮手势（`table_scroll_target`），读取在
    /// `layout_table_cells` —— 那里把 cells 的 x 一次性减成屏幕位，
    /// 之后绘制 / 命中 / 光标全从 PaintedCell 派生，不需要第二份状态。
    pub table_scroll_x: std::collections::HashMap<antheia_layout::BlockId, f32>,
    /// 磁盘上为这份文档存过的列宽（BACKLOG F-05），按表格 `BlockId` 索引。
    ///
    /// 与 `table_cols` 分开存的原因：后者的 key 里带主题 / 字号 / 视图
    /// 模式这些会话内会变的量，换个主题就全体 miss、退回自然列宽；
    /// 而「用户拖好的列宽」应该跟文件走 —— 跨会话、跨主题都成立。
    /// 绘制侧的列宽缓存 miss 时先来这里找，找不到才自然测量。
    pub table_widths_loaded: std::collections::HashMap<antheia_layout::BlockId, Vec<f32>>,
    /// 光标所在表格的冻结列宽（STABILITY R4）。由 `doc_view` 每帧维护。
    pub(crate) table_freeze: Option<crate::doc_view::TableFreeze>,
    /// 稳定性探针（STABILITY P0）：上一帧的（文档代次, 光标, 光标屏幕 y, 滚动偏移）。
    pub(crate) stab_probe: Option<(u64, usize, f32, f32)>,
    /// 「光标没动、文档没改、视口没滚，光标行却在屏幕上挪了」的累计次数。
    pub(crate) stab_shifts: u64,
    pub(super) table_resize: Option<TableResize>,
    /// 表格当前焦点格（Excel 式的「当前单元格」）。
    ///
    /// 只由鼠标按下、键盘导航、点击设置；**编辑内容时不维护它** ——
    /// 格子随源码变化，把偏移存下来再接内容就是一颗雷（表格上方插一个
    /// 字，所有存下来的格子就全错位）。所以在 `after_edit` 里直接清空，
    /// 之后一律回退到「光标所在格」。这样「选区落在哪一格」永远是
    /// **现算**的，不可能是过期值。
    pub(crate) table_focus: Option<TableFocus>,
    /// 用户偏好与最近文件，保存为轻量 JSON。
    pub settings: crate::session::Settings,
    pub external_stamp: Option<std::time::SystemTime>,
    pub external_warning: bool,
    /// 外部冲突三路合并（F-06）的 **base**：上次打开/保存时已知的文件
    /// 内容。`None` = 没有可用基准（未命名文档、超大文档、已经合并过
    /// 一次带冲突），此时横幅只提供「重新加载 / 覆盖」两条老路。
    ///
    /// 上限 8MiB（与 `last_text` 同一政策）：base 是一份全文副本，
    /// 更大的文档为合并常驻一份不划算 —— 那类文档用户也更可能用
    /// 专门的工具处理。
    /// 窗口当前是否最大化（标题栏据此切「最大化 / 还原」图标）。
    /// render 每帧从 `window.window_bounds()` 同步 —— 它只有窗口句柄
    /// 才能查，而 render_titlebar 没有 window 参数。
    pub(crate) window_maximized: bool,
    pub external_base: Option<std::sync::Arc<str>>,
    /// 合并出冲突后挂起自动保存，直到用户**显式**保存一次。
    ///
    /// 为什么：冲突标记（`<<<<<<<`）在缓冲里等着手工解决，自动保存
    /// 一旦触发就会把标记写进磁盘。挂起的是「自动」；Ctrl+S 是人的
    /// 决定 —— 用户看着标记按下它，写什么是用户的选择。
    pub pending_conflict_resolution: bool,
    pub recovery_available: bool,
    /// 其它窗口槽位里还留着几份崩溃草稿（BACKLOG F-03）。
    ///
    /// 多窗口崩溃后重启只会回来一个窗口，另外几个窗口的草稿困在
    /// 各自的槽位文件里。横幅按这个数把「还有几份」说清楚，
    /// 点击时一并恢复成新标签。只在编辑器创建时数一次，恢复或
    /// 关掉横幅后归零，不逐帧扫目录。
    pub orphan_drafts: usize,
    /// 最新一份草稿的保存时刻（unix 秒），恢复提示写「N 分钟前」用。
    pub(crate) recovery_saved_at: Option<u64>,
    pub(crate) recovery_task: Option<gpui::Task<()>>,
    /// 外部修改侦测（**事件驱动**，见 `antheia_io::watch`）。
    ///
    /// 取代了早先「每 2 秒轮询 mtime」的实现：那个方案永远在跑
    /// （空闲也每 2 秒摸一次磁盘）、最坏 2 秒才反应、且受 mtime
    /// 精度限制。这里改成一个后台线程 + 一个 `try_recv`。
    pub(crate) external_watch: Option<antheia_io::FileWatcher>,
    pub(crate) external_task: Option<gpui::Task<()>>,
    /// 待释放的旧 watcher / ticker 任务（BACKLOG S5 期间发现的死锁）。
    ///
    /// `Task` 与 `FileWatcher`（内含后台线程 `JoinHandle`）的 drop 都会
    /// **同步等待**。而操作它们的地方恰好都持有 `&mut Editor`，那个
    /// 100ms ticker 任务又需要 `&mut Editor` 才能跑完一步 ——
    /// 两边互相等，就是死锁。
    ///
    /// 所以先挪进这里，等放下 `&mut self` 之后再 `take()` 出去 drop。
    pub(crate) pending_watch_teardown: Vec<antheia_io::FileWatcher>,
    /// ticker 任务的取消标志（见 `stop_external_watch` 的死锁说明）。
    ///
    /// 停 ticker 靠置位**而不靠 drop `Task`**：`Task` 的 drop 会同步等待任务结束，
    /// 而任务正可能在等 `&mut Editor` —— 持有它的正是我们自己。
    pub external_cancel: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,

    // ── 输入状态 ──────────────────────────────────────
    /// 点击拖动选择中
    pub(crate) dragging: bool,
    /// 分栏左栏（源码窗）是否正在拖选。
    pub(crate) source_selecting: bool,
    /// 光标明灭状态（位置不做动画）
    pub caret_anim: CaretAnim,
    /// 显示行号栏。默认关；设置面板里可改，随 settings.json 持久化。
    pub show_line_numbers: bool,


    /// ↑/↓ 的目标列（Typora 同款「记住横向位置」），见 [`VerticalGoal`]。
    /// 只在光标仍停在上次纵向移动的落点、且文档没改时沿用；其余任何
    /// 光标变化（点击、左右、打字）自然让它失效，不需要逐处清理。
    pub vertical_goal: Option<VerticalGoal>,
    /// 上一次推给输入法的候选框矩形；本帧几何算出来不同才重推。
    pub ime_rect: Option<Bounds<Pixels>>,
    /// 焦点是否在本窗口（定时器需要它，`is_focused` 要 `&Window`，
    /// 而定时器回调里只有 `Context`）
    pub focused: bool,
    /// 拖动时的锚点
    pub(crate) drag_anchor: usize,
    /// 输入法**正在组字**的区间（源码字节）。
    ///
    /// Windows IME 的协议是这样的：
    ///   组字中  → replace_and_mark_text_in_range(None, 组字串, 光标)
    ///   组字结束 → replace_text_in_range(None, 最终串)
    /// 两次调用之间**选区必须覆盖组字串**，否则最终串会插到组字串前面，
    /// 结果是「nihao你好」这种鬼东西 —— 用户看到的就是「中文输入法完全不能用」。
    ///
    /// 所以组字期间：选区 = 组字串的区间（不是光标），并把这个区间记在这里，
    /// 好让 marked_text_range 能报给系统。
    pub(crate) marked: Option<Range<usize>>,
    /// `marked` 区间里**当时**的文本。上屏（`replace_text_in_range`）时
    /// 校验文档里这段是否仍是它 —— 不等说明区间已过期（上次组字被打断、
    /// 或部分输入法对标点不发自陷消息），此时若仍替换旧区间，新标点会
    /// 落在**旧组字位置**而不是光标处，观感就是「光标不动 / 跳回」。
    /// 过期就回落到选区。
    pub(crate) marked_text: Option<String>,
    /// 组字串**内部**的光标（文档字节偏移，`None` = 组字串开头）。
    ///
    /// 只用来定位输入法候选窗，**不参与替换区间的计算** ——
    /// 把它设成选区的话，上屏时就只会替换掉组字串的一半，剩下的拼音留在文档里。
    pub(crate) marked_cursor: Option<usize>,
}
