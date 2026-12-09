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
        Self {
            range: at..at,
            text: text.into(),
        }
    }

    /// 删除 `range`。
    pub fn delete(range: Range<usize>) -> Self {
        Self {
            range,
            text: String::new(),
        }
    }

    /// 把 `range` 换成 `text`。
    pub fn replace(range: Range<usize>, text: impl Into<String>) -> Self {
        Self {
            range,
            text: text.into(),
        }
    }

    /// 编辑后这段文字的区间。
    pub(crate) fn new_len(&self) -> usize {
        self.text.len()
    }

    /// 字节数的净变化。
    pub(crate) fn delta(&self) -> i128 {
        self.text.len() as i128 - (self.range.end - self.range.start) as i128
    }

    /// 是否什么也不改。
    pub fn is_noop(&self) -> bool {
        self.range.start == self.range.end && self.text.is_empty()
    }
}

/// 事务违反的坐标或区间约束。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TransactionError {
    /// 编辑区间倒置。
    ReversedRange(Range<usize>),
    /// 两条编辑覆盖了同一正文区间。
    OverlappingEdits {
        previous: Range<usize>,
        next: Range<usize>,
    },
    /// 编辑区间超过当前正文。
    OutOfBounds { range: Range<usize>, len: usize },
    /// 偏移落在 UTF-8 字符内部。
    NotCharBoundary { at: usize },
    /// 编辑后正文长度溢出。
    SizeOverflow,
}

/// 一次用户操作：若干编辑 + 操作后的选区。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Transaction {
    /// 不重叠、按起点升序排列的编辑。
    pub(crate) edits: Vec<Edit>,
    /// 操作后的选区（编辑后坐标）；`None` 时按编辑自动映射原选区。
    pub(crate) selection: Option<Selection>,
    pub(crate) error: Option<TransactionError>,
}

impl Transaction {
    /// 由一组编辑构成的事务；去掉空操作并按起点排序。
    ///
    /// 无效编辑会保留在事务中，供 [`Buffer`](crate::Buffer) 在修改正文前拒绝整个事务。
    pub fn new(mut edits: Vec<Edit>) -> Self {
        edits.retain(|e| !e.is_noop());
        edits.sort_by_key(|e| (e.range.start, e.range.end));
        let error = Self::shape_error(&edits);
        Self {
            edits,
            selection: None,
            error,
        }
    }

    /// 构造并检查编辑区间顺序和重叠关系。
    pub fn try_new(edits: Vec<Edit>) -> Result<Self, TransactionError> {
        let tx = Self::new(edits);
        match tx.error.clone() {
            Some(error) => Err(error),
            None => Ok(tx),
        }
    }

    fn shape_error(edits: &[Edit]) -> Option<TransactionError> {
        let mut previous: Option<Range<usize>> = None;
        for edit in edits {
            if edit.range.start > edit.range.end {
                return Some(TransactionError::ReversedRange(edit.range.clone()));
            }
            if let Some(previous) = &previous
                && edit.range.start < previous.end
            {
                return Some(TransactionError::OverlappingEdits {
                    previous: previous.clone(),
                    next: edit.range.clone(),
                });
            }
            if previous
                .as_ref()
                .is_none_or(|previous| edit.range.end > previous.end)
            {
                previous = Some(edit.range.clone());
            }
        }
        None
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
        if self.error.is_some() {
            return at;
        }
        let mut shift = 0i128;
        for edit in &self.edits {
            if at < edit.range.start {
                break;
            }
            if edit.range.start == edit.range.end && at == edit.range.start {
                if !after_insert {
                    break;
                }
                shift += edit.delta();
                continue;
            }
            if at < edit.range.end {
                let base = edit.range.start as i128 + shift;
                let mapped = if after_insert {
                    base + edit.new_len() as i128
                } else {
                    base
                };
                return usize::try_from(mapped).unwrap_or(usize::MAX);
            }
            shift += edit.delta();
        }
        usize::try_from(at as i128 + shift).unwrap_or(usize::MAX)
    }

    /// 编辑后受影响的最小区间（编辑后坐标）；无改动时为 `None`。
    pub fn changed_range(&self) -> Option<Range<usize>> {
        if self.error.is_some() {
            return None;
        }
        let first = self.edits.first()?;
        let last = self.edits.last()?;
        let total: i128 = self.edits.iter().map(Edit::delta).sum();
        let end = usize::try_from(last.range.end as i128 + total).ok()?;
        Some(first.range.start..end.max(first.range.start))
    }
}
