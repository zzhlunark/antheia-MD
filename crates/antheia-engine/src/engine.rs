//! [`Engine`]：一篇文档的状态机。

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use antheia_md::Markdown;
use antheia_text::{Applied, Buffer, EditKind, Selection, Transaction};
use antheia_typeset::{ImageSlot, Measure, Memo};

use crate::layout::{Laid, LayoutInput, lay_out};
use crate::live::{LiveLeaf, live_leaf};
use crate::style::{Key, Theme};
use crate::{parse, query::Point};

/// 一篇文档：正文、结构、排版。
pub struct Engine {
    buffer: Buffer,
    parsed: Arc<Markdown>,
    parsed_gen: u64,
    memo: Memo,
    pub(crate) laid: Option<Laid>,
    laid_gen: u64,
    /// 各表格的横向滚动位置：顶层块序号 → 各滚动区的偏移。重新排版后照此恢复。
    pub(crate) hscroll: std::collections::HashMap<usize, Vec<f32>>,
    images: HashMap<PathBuf, ImageSlot>,
    wanted: Vec<(PathBuf, String)>,
    doc_path: Option<PathBuf>,
    /// 是否按可编辑视图显示（光标所在块露出原文）；阅读视图为 `false`。
    pub live: bool,
    /// 只读（阅读模式、分栏的预览）：拒绝一切修改，光标与选区照常。
    pub readonly: bool,
    /// 源码模式：一切都是纯文本，表格等结构不再接管按键。
    pub source: bool,
    /// 幽灵段落的位置（见 `phantom`）。
    pub(crate) phantom: Option<usize>,
    /// 正在用鼠标拖选：拖选起点所在块保持原文显示，避免拖动中排版跳动。
    pub dragging: bool,
    /// 从块外删向结构块时第一下停的位置和那个块的首行；第二下在同一位置删掉整块。
    pub(crate) armed: Option<(usize, usize)>,
    /// 输入法组字。
    preedit: Option<Arc<str>>,
    /// 上次排版后读好的图片。
    changed_images: Vec<PathBuf>,
    /// 统计：局部重解析命中次数 / 全文解析次数。
    pub stats: (u64, u64),
}

impl Engine {
    /// 以 `text` 打开一篇文档。
    pub fn new(text: &str, doc_path: Option<PathBuf>) -> Self {
        let buffer = Buffer::new(text);
        let parsed = Arc::new(parse::full(&buffer));
        Engine {
            parsed_gen: buffer.generation(),
            buffer,
            parsed,
            memo: Memo::default(),
            laid: None,
            laid_gen: u64::MAX,
            hscroll: Default::default(),
            images: HashMap::new(),
            wanted: Vec::new(),
            doc_path,
            live: true,
            readonly: false,
            source: false,
            phantom: None,
            armed: None,
            dragging: false,
            preedit: None,
            stats: (0, 0),
            changed_images: Vec::new(),
        }
    }

    /// 正文缓冲（只读）。
    pub fn buffer(&self) -> &Buffer {
        &self.buffer
    }

    pub(crate) fn buffer_mut(&mut self) -> &mut Buffer {
        &mut self.buffer
    }

    /// 撤销历史（结束合并等）。
    pub fn history(&mut self) -> &mut antheia_text::History {
        self.buffer.history()
    }

    /// 解析结果。
    pub fn parsed(&self) -> &Arc<Markdown> {
        &self.parsed
    }

    /// 应用一次编辑：正文、解析同步更新；排版在下一次 [`Engine::layout`] 时按块更新。
    pub fn apply(&mut self, tx: Transaction, kind: EditKind) -> Option<Applied> {
        if self.readonly {
            return None;
        }
        let applied = self.buffer.apply(tx, kind)?;
        self.after_edit(&applied);
        Some(applied)
    }

    /// 撤销。
    pub fn undo(&mut self) -> Option<Applied> {
        if self.readonly {
            return None;
        }
        let applied = self.buffer.undo()?;
        self.after_edit(&applied);
        Some(applied)
    }

    /// 重做。
    pub fn redo(&mut self) -> Option<Applied> {
        if self.readonly {
            return None;
        }
        let applied = self.buffer.redo()?;
        self.after_edit(&applied);
        Some(applied)
    }

    fn after_edit(&mut self, applied: &Applied) {
        self.phantom = None;
        self.armed = None;
        let local = parse::reparse(&mut self.parsed, &self.buffer, applied);
        if local { self.stats.0 += 1 } else { self.stats.1 += 1 }
        self.parsed_gen = self.buffer.generation();
        self.settle_selection(None);
    }

    /// 设置选区。
    pub fn set_selection(&mut self, sel: Selection) {
        self.phantom = None;
        self.armed = None;
        let old = self.buffer.selection().head;
        self.buffer.set_selection(sel);
        self.settle_selection(Some(sel.head >= old));
    }

    /// 设置（或清除）输入法组字；组字排进光标所在的块。
    pub fn set_preedit(&mut self, preedit: Option<&str>) {
        self.preedit = preedit.filter(|p| !p.is_empty()).map(Arc::from);
    }

    /// 光标所在（或 `at` 处）的表格；源码模式下没有「表格」，只有文字。
    pub(crate) fn table_at(&self, at: usize) -> Option<LiveLeaf> {
        if self.source {
            return None;
        }
        // 表格可能套在列表、引用里：只按表格自己的范围算，光标在它前面的记号上时不算在表格里。
        let mut l = live_leaf(&self.parsed, &self.buffer, at).filter(|l| l.table)?;
        l.range = l.leaf.clone();
        (l.range.start <= at && at <= l.range.end).then_some(l)
    }

    /// 光标所在的叶子块（可编辑视图下）。
    pub fn live_leaf(&self) -> Option<LiveLeaf> {
        if !self.live {
            return None;
        }
        live_leaf(&self.parsed, &self.buffer, self.buffer.selection().head)
    }

    /// 文档换了位置（另存为）：相对路径的图片按新目录找。
    pub fn set_doc_path(&mut self, path: Option<PathBuf>) {
        if self.doc_path != path {
            self.doc_path = path;
            self.laid = None;
        }
    }

    /// 图片地址对应的文件（或远程地址）。
    pub fn resolve_image(&self, url: &str) -> Option<PathBuf> {
        crate::images::image_path(self.doc_path.as_deref(), url)
    }

    /// 图片是否读取失败。
    pub fn image_failed(&self, path: &std::path::Path) -> bool {
        matches!(self.images.get(path), Some(ImageSlot::Failed))
    }

    /// 图片的像素尺寸（已读好时）。
    pub fn image_pixels(&self, path: &std::path::Path) -> Option<(u32, u32)> {
        match self.images.get(path)? {
            ImageSlot::Ready { width, height, .. } => Some((*width, *height)),
            _ => None,
        }
    }

    /// 图片读好（或失败）后登记；下一次排版按新尺寸。
    pub fn set_image(&mut self, path: PathBuf, slot: ImageSlot) {
        self.images.insert(path.clone(), slot);
        self.changed_images.push(path);
    }

    /// 排版遇到、尚未登记的图片（本地路径与原文地址）；取走后清空。
    pub fn take_wanted(&mut self) -> Vec<(PathBuf, String)> {
        std::mem::take(&mut self.wanted)
    }

    /// 按条件排版并返回结果；正文、光标块、组字、条件都没变时直接返回上次的结果。
    pub fn layout(&mut self, key: Key, theme: &Theme, measure: &mut dyn Measure) -> &Laid {
        // 有选区时按渲染后的样子显示（加粗等操作后直接看到效果）；只有鼠标拖选进行中、
        // 选区仍在起点所在块里时保持原文，避免拖动中排版跳动。
        let sel = self.buffer.selection();
        let (phantom, live) = if key.source {
            // 源码布局不使用当前块或预备段落，光标移动不应让全文重新分段。
            (None, None)
        } else {
            let phantom = self.phantom.filter(|&p| sel.is_empty() && sel.head == p);
            let live = self.live_leaf().filter(|_| phantom.is_none()).filter(|l| {
                sel.is_empty() || self.dragging && (l.range.contains(&sel.anchor) || l.range.end == sel.anchor)
            });
            (phantom, live)
        };
        let fresh = self.laid.as_ref().is_some_and(|l| {
            l.key == key
                && self.laid_gen == self.buffer.generation()
                && self.changed_images.is_empty()
                && l.live.as_ref().map(|(leaf, p)| (leaf, p)) == live.as_ref().map(|leaf| (leaf, &self.preedit))
                && l.phantom.map(|s| s.at) == phantom
                && (phantom.is_none() || l.phantom_preedit == self.preedit)
        });
        if !fresh {
            let input = LayoutInput {
                parsed: &self.parsed,
                buffer: &self.buffer,
                key,
                theme,
                live: live.as_ref(),
                preedit: self.preedit.clone(),
                doc_path: self.doc_path.as_deref(),
                images: &self.images,
                changed: &self.changed_images,
                phantom,
            };
            let (laid, wanted) = lay_out(input, measure, &mut self.memo, self.laid.as_ref());
            for w in wanted {
                if !self.images.contains_key(&w.0) {
                    self.images.insert(w.0.clone(), ImageSlot::Loading);
                    self.wanted.push(w);
                }
            }
            self.laid = Some(laid);
            self.restore_hscroll();
            self.changed_images.clear();
            self.laid_gen = self.buffer.generation();
        }
        self.laid.as_ref().expect("刚排过版")
    }

    /// 上一次的排版结果（未排过时为 `None`）。
    pub fn laid(&self) -> Option<&Laid> {
        self.laid.as_ref()
    }

    /// 光标的位置（基于上一次排版）。
    pub fn caret_point(&self) -> Option<Point> {
        self.laid.as_ref()?.point_of(self.buffer.selection().head)
    }
}
