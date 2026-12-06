// 移植自 Winc（https://github.com/DEEIX-AI/Winc，Apache-2.0 License），原文件 crates/winc-typeset/src/lib.rs；按职责拆分。

use super::*;

/// 排版用到的颜色，由配色推出来，换主题时跟着变。
///
/// 边框、底色都是正文色的低不透明度值：深色主题取 20%/12%/5%/3%，浅色主题取
/// 16%/8%/4%/2.5%。
#[derive(Clone, Copy)]
pub struct Colors {
    /// 正文和标题的颜色。
    pub text: Color,
    /// 次要颜色，六级标题、引用正文、提示块的说明用。
    pub muted: Color,
    /// 链接颜色，取配色的强调色。
    pub(crate) link: Color,
    /// 边框、分隔线、表格线的颜色。
    pub(crate) border: Color,
    /// 行内代码的底色。
    pub(crate) code_inline: Color,
    /// 代码块的底色，编辑时显示原文的代码框同样使用。
    pub(crate) code_block: Color,
    /// 表格表头的底色。
    pub(crate) table_head: Color,
    /// 表格外框的颜色：比分隔线（`border`）淡，表格不显得沉重。
    pub(crate) table_frame: Color,
    /// 表格行之间横线的颜色：比外框更淡。
    pub(crate) table_line: Color,
}

impl Colors {
    /// 由正文色 `text`、次要色 `muted`、强调色 `accent` 推出排版用的颜色；`dark` 为深色主题，
    /// 深色、浅色主题各取一组不透明度。
    pub fn new(text: Color, muted: Color, accent: Color, dark: bool) -> Colors {
        Colors {
            text,
            muted,
            link: accent,
            border: text.alpha(if dark { 0.2 } else { 0.16 }),
            code_inline: text.alpha(if dark { 0.12 } else { 0.08 }),
            code_block: text.alpha(if dark { 0.05 } else { 0.04 }),
            table_head: text.alpha(if dark { 0.06 } else { 0.04 }),
            table_frame: text.alpha(if dark { 0.14 } else { 0.11 }),
            table_line: text.alpha(if dark { 0.09 } else { 0.07 }),
        }
    }

    /// 提示块（`[!NOTE]` 这类）的竖条和标题颜色，按种类区分。
    pub(crate) fn alert(dark: bool, alert: Alert) -> Color {
        let (light, night) = match alert {
            Alert::Note => (0x0969da, 0x4493f8),
            Alert::Tip => (0x1a7f37, 0x3fb950),
            Alert::Important => (0x8250df, 0xab7df8),
            Alert::Warning => (0x9a6700, 0xd29922),
            Alert::Caution => (0xd1242f, 0xf85149),
        };
        Color::hex(if dark { night } else { light })
    }
}

/// 排版时的上下文。
pub struct Cx<'a, 'f> {
    /// 量字宽、画图用的绘制上下文。
    pub frame: &'a mut (dyn Measure + 'f),
    /// 正文字号（逻辑像素），标题、代码按它缩放。
    pub base: f32,
    /// 返回语法标记对应的颜色，用于代码的高亮。
    pub token: &'a dyn Fn(TokenKind) -> Color,
    /// 编辑区的底色，图的填充色由它与强调色混合得到。
    pub surface: Color,
    /// 强调色。
    pub accent: Color,
    /// 由配色推出的排版颜色。
    pub colors: Colors,
    /// 是否深色主题。
    pub dark: bool,
    /// 已读好的图片，按路径查。
    pub images: &'a HashMap<PathBuf, ImageSlot>,
    /// 返回图片地址对应的本地文件；不显示该图片时返回 `None`。
    pub image_path: &'a dyn Fn(&str) -> Option<PathBuf>,
    /// 排版时遇到、还没读过的图片：本地路径和文件里写的地址。
    pub wanted: Vec<(PathBuf, String)>,
    /// 跨次排版留着的排版缓存。
    pub memo: &'a mut Memo,
    /// 点过、和原来开合相反的折叠块（见 `details_id`）。
    pub toggled: &'a HashSet<u64>,
    /// 正在排的块的文字（见 [`LaidBlock::text`]）和它的字符数。
    pub text: String,
    /// `text` 的字符数。
    pub chars: usize,
    /// 可编辑的预览中，正在排的顶层块里光标所在的叶子块：显示原文，见 [`Raw`]。
    pub raw: Option<Raw>,
    /// 光标所在的表格里显示原文的那一格，见 `Cx::live_cell`；排这张表时取走。
    pub cell: Option<LiveCell>,
    /// 这一块中是否排入了输入法组字（[`Raw::preedit`]）；为真时，绘制光标时不再重复绘制组字文字。
    pub preedit: bool,
    /// 代码块是否在左侧显示从 1 起的行号。
    pub line_numbers: bool,
    /// mermaid 图的高度上限（逻辑像素），不限时为无穷大。
    pub tall: f32,
    /// 当前顶层块是文中第几个内容相同的块（从 0 起），见 `Cx::toggle_id`。
    pub repeat: u32,
    /// 当前顶层块中各开合标识出现的次数，见 `Cx::toggle_id`。
    pub toggles: HashMap<u64, u32>,
    /// 比正文一栏宽的表格可以占用的两侧留白（左，右）（逻辑像素），不占用时为 0。
    ///
    /// 列宽不受影响，只决定表格摆在哪里、超出多少才横向滚动；左侧只用于不缩进的表格。
    pub bleed: (f32, f32),
}

/// 解析之后的改动：解析结果中的原文位置换算为当前文字中的位置（字节偏移）。
///
/// 改动都从 `from` 起，其后的文字共移动 `delta` 个字节，之前的位置不变。重新解析之前在多处
/// 输入时，两处之间的位置按全部改动换算，有偏差；重新解析后位置恢复准确。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Drift {
    /// 第一处改动的位置。
    pub from: usize,
    /// 改动后文字长度的变化。
    pub delta: isize,
}

impl Drift {
    /// 解析之后没有改动。
    pub const NONE: Drift = Drift {
        from: usize::MAX,
        delta: 0,
    };

    /// 返回解析结果中一个字或一段范围的终点 `at` 在当前文字中的位置。
    ///
    /// 位于 `from` 处的字排在插入的文字之后；删去的文字中的位置落在 `from`。
    pub fn moved(self, at: usize) -> usize {
        if at < self.from {
            at
        } else {
            at.saturating_add_signed(self.delta).max(self.from)
        }
    }

    /// 返回解析结果中一段范围的起点 `at` 在当前文字中的位置：在起点处插入的文字属于该范围。
    pub fn moved_start(self, at: usize) -> usize {
        if at <= self.from { at } else { self.moved(at) }
    }

    /// 返回相对起点为 `start` 的一段原文的改动。
    ///
    /// 起点位于改动之后时整段一起移动，段内的相对位置不变。
    pub fn within(self, start: usize) -> Drift {
        match self.from.checked_sub(start) {
            Some(from) if self.delta != 0 => Drift {
                from,
                delta: self.delta,
            },
            _ => Drift::NONE,
        }
    }
}
