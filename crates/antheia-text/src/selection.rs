//! 选区：锚点 + 活动端，均为字节偏移；`anchor > head` 是反向选择。

use std::ops::Range;

/// 选区。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Selection {
    /// 锚点：扩展选区时不动的一端。
    pub anchor: usize,
    /// 活动端：光标所在的一端。
    pub head: usize,
}

impl Selection {
    /// 位于 `at` 的光标。
    pub const fn caret(at: usize) -> Self {
        Self { anchor: at, head: at }
    }

    /// 从 `anchor` 到 `head` 的选区。
    pub const fn new(anchor: usize, head: usize) -> Self {
        Self { anchor, head }
    }

    /// 是否只是光标。
    pub fn is_empty(&self) -> bool {
        self.anchor == self.head
    }

    /// 较小的一端。
    pub fn start(&self) -> usize {
        self.anchor.min(self.head)
    }

    /// 较大的一端。
    pub fn end(&self) -> usize {
        self.anchor.max(self.head)
    }

    /// 选中的字节区间。
    pub fn range(&self) -> Range<usize> {
        self.start()..self.end()
    }

    /// 按映射函数移动两端（编辑后重定位用）。
    pub fn map(self, f: impl Fn(usize) -> usize) -> Self {
        Self { anchor: f(self.anchor), head: f(self.head) }
    }
}
