//! 坐标换算：字符边界、行、UTF-16。

use crate::Buffer;
use std::ops::Range;

impl Buffer {
    /// 把 `at` 向前钳到最近的字符边界（且不超过正文长度）。
    pub fn floor_boundary(&self, at: usize) -> usize {
        let at = at.min(self.len());
        let ch = self.rope.byte_to_char(at);
        self.rope.char_to_byte(ch)
    }

    /// 把 `at` 向后钳到最近的字符边界。
    pub fn ceil_boundary(&self, at: usize) -> usize {
        let at = at.min(self.len());
        let floor = self.floor_boundary(at);
        if floor == at { at } else { self.rope.char_to_byte(self.rope.byte_to_char(at) + 1) }
    }

    /// 前一个字符的起点（`at` 已在开头时返回 0）。
    pub fn prev_char(&self, at: usize) -> usize {
        let ch = self.rope.byte_to_char(self.floor_boundary(at));
        self.rope.char_to_byte(ch.saturating_sub(1))
    }

    /// 后一个字符的起点（`at` 已在末尾时返回正文长度）。
    pub fn next_char(&self, at: usize) -> usize {
        let ch = self.rope.byte_to_char(self.floor_boundary(at));
        self.rope.char_to_byte((ch + 1).min(self.rope.len_chars()))
    }

    /// `at` 所在行号（从 0 起）。
    pub fn line_of(&self, at: usize) -> usize {
        self.rope.byte_to_line(at.min(self.len()))
    }

    /// 第 `line` 行的字节区间，不含行尾换行符。
    pub fn line_range(&self, line: usize) -> Range<usize> {
        let line = line.min(self.rope.len_lines().saturating_sub(1));
        let start = self.rope.line_to_byte(line);
        let next = self.rope.line_to_byte((line + 1).min(self.rope.len_lines()));
        let slice = self.rope.byte_slice(start..next);
        let mut end = next;
        if slice.len_bytes() > 0 && slice.byte(slice.len_bytes() - 1) == b'\n' {
            end -= 1;
        }
        start..end
    }

    /// 行数（空文档为 1）。
    pub fn line_count(&self) -> usize {
        self.rope.len_lines()
    }

    /// 字节偏移换算成 UTF-16 码元偏移（输入法接口用）。
    pub fn utf16_of(&self, at: usize) -> usize {
        let ch = self.rope.byte_to_char(self.floor_boundary(at));
        self.rope.char_to_utf16_cu(ch)
    }

    /// UTF-16 码元偏移换算回字节偏移。
    pub fn byte_of_utf16(&self, cu: usize) -> usize {
        let cu = cu.min(self.rope.len_utf16_cu());
        self.rope.char_to_byte(self.rope.utf16_cu_to_char(cu))
    }
}
