// 移植自 Winc（https://github.com/DEEIX-AI/Winc，Apache-2.0 License），原文件 crates/winc-typeset/src/lib.rs；按职责拆分。

use super::*;

/// 一个排好版的顶层块：要画的项，坐标相对块的左上角。
#[derive(Default, Clone)]
pub struct LaidBlock {
    /// 块的高度（逻辑像素）。
    pub height: f32,
    /// 要画的项，按绘制先后排列。
    pub items: Vec<Item>,
    /// 标题的锚点（小写、空格换成 `-`、去掉标点）和所在高度，`[跳转](#标题)` 用。
    pub anchors: Vec<(String, f32)>,
    /// 块里能选中的文字连起来：段落、单元格、代码行之间是换行，折行处不加。
    ///
    /// 选中、复制、查找都按它，位置是字符偏移。
    pub text: Box<str>,
    /// `text` 有多少个字符。
    pub chars: usize,
    /// 按高度找看得见的项用（见 [`LaidBlock::visible`]）。
    ///
    /// `tall` 是高的项（代码块的底色、引用的竖条、表格的竖线、大图）的序号，`short` 是矮的项
    /// 按上边缘排好的（上边缘，序号）。
    pub(crate) tall: Vec<u32>,
    pub(crate) short: Vec<(f32, u32)>,
    /// 排版这一块时使用的排版缓存条目，见 [`Memo::sweep`]。
    pub memo: Box<[u64]>,
    /// 输入法组字是否排在这一块中，见 [`Cx::preedit`]。
    pub preedit: bool,
    /// 比正文宽、可以横向滚动的表格，按项的先后排列。
    pub scrolls: Vec<Scroller>,
    /// 显示原文的块中渲染结果的第一项和上边缘（见 [`Out::preview`]）。
    pub preview: Option<(u32, f32)>,
    /// 要画的项已经释放时留下的内容（见 [`LaidBlock::shed`]）；项都在时为 `None`。
    pub(crate) shed: Option<Box<Shed>>,
}

/// 释放了要画的项的块留下的内容：重排时判断是否受影响，以及按链接定位。
#[derive(Default, Clone)]
pub(crate) struct Shed {
    /// 块里用到的图片。
    pub(crate) images: Box<[PathBuf]>,
    /// 块里各个链接的地址和范围的上边缘、高度（块里的坐标，逻辑像素）。
    pub(crate) links: Box<[(Arc<str>, f32, f32)]>,
}

/// 比显示区域宽的表格：表格的各项按自然宽度排版，绘制时横向平移、裁剪到显示区域内。
#[derive(Debug, Clone)]
pub struct Scroller {
    /// 属于该表格的项（[`LaidBlock::items`] 的序号）。
    pub items: std::ops::Range<u32>,
    /// 显示表格的区域（块里的坐标）：正文一栏及两侧可占用的留白（见 [`Cx::bleed`]），
    /// 高度含表格下方的滚动条。
    pub rect: Rect,
    /// 表格的总宽度（逻辑像素）。
    pub content: f32,
    /// 当前向左滚过的距离；`items` 已经按它平移过。
    pub offset: f32,
}

impl Scroller {
    /// 最大横向滚动距离（逻辑像素）。
    pub fn max(&self) -> f32 {
        (self.content - self.rect.w).max(0.0)
    }
}

/// 表格外框的圆角半径（逻辑像素），与代码块的圆角相近。
pub(crate) const TABLE_RADIUS: f32 = 6.0;

/// 返回沿 `rect` 内侧描一圈、圆角半径为 `radius` 的外框的线段和圆弧：线宽 1 时恰好落在 `rect` 的
/// 最外一圈像素上。
pub fn rounded_frame(rect: Rect, radius: f32) -> Vec<Stroke> {
    use std::f32::consts::{FRAC_PI_2, PI};
    let (l, t) = (rect.x + 0.5, rect.y + 0.5);
    let (r, b) = (rect.right() - 0.5, rect.bottom() - 0.5);
    let k = radius.min((r - l) / 2.0).min((b - t) / 2.0).max(0.0);
    vec![
        Stroke::Line(l + k, t, r - k, t),
        Stroke::Line(r, t + k, r, b - k),
        Stroke::Line(r - k, b, l + k, b),
        Stroke::Line(l, b - k, l, t + k),
        Stroke::Arc(l + k, t + k, k, -PI, -FRAC_PI_2),
        Stroke::Arc(r - k, t + k, k, -FRAC_PI_2, 0.0),
        Stroke::Arc(r - k, b - k, k, 0.0, FRAC_PI_2),
        Stroke::Arc(l + k, b - k, k, FRAC_PI_2, PI),
    ]
}

/// 表格文字与正文字号之比：表格比正文小一级。
pub(crate) const TABLE_TEXT: f32 = 0.875;

/// 可横向滚动的表格下方为滚动条留出的高度（逻辑像素）。
pub const SCROLL_BAR_ROOM: f32 = 10.0;

/// 高项与矮项的分界（逻辑像素，取自调参）：高度超过该值的项算「高的」，每次绘制都检查一遍；
/// 矮的项按上边缘二分查找。
pub(crate) const TALL: f32 = 120.0;

impl LaidBlock {
    /// 创建一个排好的顶层块，同时按高度建好查找可见项的索引。
    pub fn new(
        height: f32,
        items: Vec<Item>,
        anchors: Vec<(String, f32)>,
        text: Box<str>,
        chars: usize,
        memo: Box<[u64]>,
    ) -> LaidBlock {
        let (mut tall, mut short) = (Vec::new(), Vec::new());
        for (i, item) in items.iter().enumerate() {
            let (top, bottom) = item.span_y();
            if bottom - top > TALL {
                tall.push(i as u32);
            } else {
                short.push((top, i as u32));
            }
        }
        short.sort_by(|a, b| a.0.total_cmp(&b.0));
        LaidBlock {
            height,
            items,
            anchors,
            text,
            chars,
            tall,
            short,
            memo,
            preedit: false,
            scrolls: Vec::new(),
            preview: None,
            shed: None,
        }
    }

    /// 把第 `k` 个横向滚动区滚到 `offset`（自动夹在范围内），里面的项一起平移，光标、选区、
    /// 点击随之对齐。返回是否有变化。
    pub fn scroll_to(&mut self, k: usize, offset: f32) -> bool {
        let Some(s) = self.scrolls.get_mut(k) else { return false };
        let offset = offset.clamp(0.0, s.max()).round();
        let dx = s.offset - offset;
        if dx == 0.0 {
            return false;
        }
        s.offset = offset;
        for i in s.items.clone() {
            let item = &mut self.items[i as usize];
            *item = item.moved(dx, 0.0, 0);
        }
        true
    }

    /// 返回释放了要画的项的同一块：高度、锚点、文字不变，另记下用到的图片和链接。
    ///
    /// 很长的文档中离视口远的块以这种形式保留，占用的内存只与文字的长度有关；回到视口附近时
    /// 重新排版。
    pub fn shed(&self) -> LaidBlock {
        let images = self.items.iter().filter_map(|item| match item {
            Item::Image { path, .. } => Some(path.clone()),
            _ => None,
        });
        let links = self.items.iter().filter_map(|item| match item {
            Item::Link { rect, url } => Some((Arc::clone(url), rect.y, rect.h)),
            _ => None,
        });
        LaidBlock {
            height: self.height,
            anchors: self.anchors.clone(),
            text: self.text.clone(),
            chars: self.chars,
            shed: Some(Box::new(Shed {
                images: images.collect(),
                links: links.collect(),
            })),
            ..LaidBlock::default()
        }
    }

    /// 要画的项是否已经释放。
    pub fn is_shed(&self) -> bool {
        self.shed.is_some()
    }

    /// 返回块里第一个指向 `url` 的链接的上边缘和高度（块里的坐标，逻辑像素）。
    pub fn link_box(&self, url: &str) -> Option<(f32, f32)> {
        let kept = self.shed.iter().flat_map(|shed| shed.links.iter());
        let kept = kept.map(|(u, y, h)| (&**u, *y, *h));
        let drawn = self.items.iter().filter_map(|item| match item {
            Item::Link { rect, url } => Some((&**url, rect.y, rect.h)),
            _ => None,
        });
        let mut links = kept.chain(drawn);
        links.find(|(u, ..)| *u == url).map(|(_, y, h)| (y, h))
    }

    /// 第 `item` 项所在的可横向滚动的表格的序号（[`LaidBlock::scrolls`]）；不在其中时为 `None`。
    pub fn scroller_of(&self, item: usize) -> Option<usize> {
        let item = u32::try_from(item).ok()?;
        self.scrolls.iter().position(|s| s.items.contains(&item))
    }

    /// 块里有没有用到 `paths` 里的图片（排版时还在读的也算）。
    pub fn uses_any(&self, paths: &[PathBuf]) -> bool {
        let kept = self.shed.iter().flat_map(|shed| shed.images.iter());
        let drawn = self.items.iter().filter_map(|item| match item {
            Item::Image { path, .. } => Some(path),
            _ => None,
        });
        !paths.is_empty() && kept.chain(drawn).any(|path| paths.contains(path))
    }

    /// 块里有没有指向 `url` 的链接。
    pub fn links_to(&self, url: &str) -> bool {
        self.link_box(url).is_some()
    }

    /// 和 `y0..y1`（块里的坐标）有交集的项的序号，按原来的先后（先画的底色在下面）。
    ///
    /// 长列表、长表格、长代码块是一个顶层块，里面成千上万项，每帧只看屏上那些。
    pub fn visible(&self, y0: f32, y1: f32, out: &mut Vec<u32>) {
        out.clear();
        let hit = |i: u32| {
            let (top, bottom) = self.items[i as usize].span_y();
            bottom >= y0 && top <= y1
        };
        out.extend(self.tall.iter().copied().filter(|&i| hit(i)));
        let from = self.short.partition_point(|&(top, _)| top < y0 - TALL);
        let to = self.short.partition_point(|&(top, _)| top <= y1);
        out.extend(
            self.short[from..to.max(from)]
                .iter()
                .map(|&(_, i)| i)
                .filter(|&i| hit(i)),
        );
        out.sort_unstable();
    }
}
