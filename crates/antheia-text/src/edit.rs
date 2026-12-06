//! 编辑与事务。
//!
//! [`Edit`] 是一次替换：把编辑前正文的 `range` 换成 `text`。一个 [`Transaction`] 由若干互不
//! 重叠、按起点排序的编辑组成（多光标、表格整列修改都是一个事务），坐标一律是编辑前的
//! 正文坐标，应用时从后往前替换，彼此不干扰。

use std::ops::Range;

use crate::Selection;

/// 一次替换：编辑前正文的 `range` 换成 `text`。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Edit {
    /// 被替换的区间（编辑前坐标）。
    pub range: Range<usize>,
    /// 替换成的文字。
    pub text: String,
}

impl Edit {
    /// 在 `at` 插入 `text`。
    pub fn insert(at: usize, text: impl Into<String>) -> Self {
        Self { range: at..at, text: text.into() }
    }

    /// 删除 `range`。
    pub fn delete(range: Range<usize>) -> Self {
        Self { range, text: String::new() }
    }

    /// 把 `range` 换成 `text`。
    pub fn replace(range: Range<usize>, text: impl Into<String>) -> Self {
        Self { range, text: text.into() }
    }

    /// 编辑后这段文字的区间。
    pub(crate) fn new_len(&self) -> usize {
        self.text.len()
    }

    /// 字节数的净变化。
    pub(crate) fn delta(&self) -> isize {
        self.text.len() as isize - self.range.len() as isize
    }

    /// 是否什么也不改。
    pub fn is_noop(&self) -> bool {
        self.range.is_empty() && self.text.is_empty()
    }
}

/// 一次用户操作：若干编辑 + 操作后的选区。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Transaction {
    /// 互不重叠、按起点升序（构造时整理）。
    pub(crate) edits: Vec<Edit>,
    /// 操作后的选区（编辑后坐标）；`None` 时按编辑自动映射原选区。
    pub(crate) selection: Option<Selection>,
}

impl Transaction {
    /// 由一组编辑构成的事务；去掉空操作、按起点排序。
    ///
    /// 编辑区间相互重叠是调用方的逻辑错误：调试构建里 panic 好让测试抓到；发布构建里丢掉
    /// 和前面重叠的那几个编辑，宁可少改一点也不能让程序退出、丢掉没保存的内容。
    pub fn new(mut edits: Vec<Edit>) -> Self {
        edits.retain(|e| !e.is_noop());
        edits.sort_by_key(|e| (e.range.start, e.range.end));
        let mut end = 0;
        edits.retain(|e| {
            let ok = e.range.start >= end;
            debug_assert!(ok, "事务内的编辑区间重叠：..{end} 与 {:?}", e.range);
            if ok {
                end = e.range.end;
            }
            ok
        });
        Self { edits, selection: None }
    }

    /// 单个编辑的事务。
    pub fn single(edit: Edit) -> Self {
        Self::new(vec![edit])
    }

    /// 指定操作后的选区（编辑后坐标）。
    pub fn with_selection(mut self, sel: Selection) -> Self {
        self.selection = Some(sel);
        self
    }

    /// 各编辑（编辑前坐标，升序）。
    pub fn edits(&self) -> &[Edit] {
        &self.edits
    }

    /// 是否没有任何改动。
    pub fn is_empty(&self) -> bool {
        self.edits.is_empty()
    }

    /// 把编辑前的偏移映射到编辑后。落在被替换区间内的偏移：`after_insert` 为真时贴到新文字
    /// 末尾，否则贴到开头。
    pub fn map_offset(&self, at: usize, after_insert: bool) -> usize {
        let mut shift: isize = 0;
        for e in &self.edits {
            if at < e.range.start {
                break;
            }
            if e.range.is_empty() && at == e.range.start {
                // 纯插入点：贴后则跨过新文字，贴前则停在原处。
                if !after_insert {
                    break;
                }
                shift += e.delta();
                continue;
            }
            if at < e.range.end {
                let base = (e.range.start as isize + shift) as usize;
                return if after_insert { base + e.new_len() } else { base };
            }
            shift += e.delta();
        }
        (at as isize + shift) as usize
    }

    /// 编辑后受影响的最小区间（编辑后坐标）；无改动时为 `None`。
    pub fn changed_range(&self) -> Option<Range<usize>> {
        let first = self.edits.first()?;
        let last = self.edits.last()?;
        let total: isize = self.edits.iter().map(Edit::delta).sum();
        let end = (last.range.end as isize + total) as usize;
        Some(first.range.start..end.max(first.range.start))
    }
}
