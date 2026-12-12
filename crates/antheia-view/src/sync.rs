//! 分栏预览同步：整块比较 Rope 字节，只对首尾不同的块定位字符边界。

use antheia_engine::text::{Edit, EditKind, Selection, Transaction};

use crate::DocEditor;

impl DocEditor {
    /// 让只读预览跟随另一编辑器，只复制有变化的文字并局部更新解析。
    pub fn sync_text_from(&mut self, source: &DocEditor) {
        let old = self.engine.buffer();
        let new = source.engine.buffer();
        let (old_rope, new_rope) = (old.rope(), new.rope());
        let (old_len, new_len) = (old.len(), new.len());
        let prefix = common_prefix(old_rope.chunks(), new_rope.chunks());
        let prefix = old.floor_boundary(prefix).min(new.floor_boundary(prefix));
        if prefix == old_len && prefix == new_len {
            return;
        }
        let suffix = common_suffix(
            old_rope.chunks_at_byte(old_len).0.reversed(),
            new_rope.chunks_at_byte(new_len).0.reversed(),
            old_len.min(new_len) - prefix,
        );
        let suffix = (old_len - old.ceil_boundary(old_len - suffix))
            .min(new_len - new.ceil_boundary(new_len - suffix));
        let replacement = new.slice(prefix..new_len - suffix).into_owned();
        let caret = new.floor_boundary(old.selection().head.min(new_len));
        let readonly = std::mem::replace(&mut self.engine.readonly, false);
        self.engine.apply(
            Transaction::single(Edit::replace(prefix..old_len - suffix, replacement))
                .with_selection(Selection::caret(caret)),
            EditKind::Other,
        );
        self.engine.readonly = readonly;
        self.revision += 1;
    }
}

fn common_prefix<'a>(
    mut old_chunks: impl Iterator<Item = &'a str>,
    mut new_chunks: impl Iterator<Item = &'a str>,
) -> usize {
    let mut old = old_chunks.next().unwrap_or_default().as_bytes();
    let mut new = new_chunks.next().unwrap_or_default().as_bytes();
    let mut matched = 0;
    loop {
        let length = old.len().min(new.len());
        if old[..length] != new[..length] {
            return matched
                + old[..length]
                    .iter()
                    .zip(&new[..length])
                    .take_while(|(a, b)| a == b)
                    .count();
        }
        matched += length;
        old = &old[length..];
        new = &new[length..];
        if old.is_empty() {
            let Some(chunk) = old_chunks.next() else {
                return matched;
            };
            old = chunk.as_bytes();
        }
        if new.is_empty() {
            let Some(chunk) = new_chunks.next() else {
                return matched;
            };
            new = chunk.as_bytes();
        }
    }
}

fn common_suffix<'a>(
    mut old_chunks: impl Iterator<Item = &'a str>,
    mut new_chunks: impl Iterator<Item = &'a str>,
    limit: usize,
) -> usize {
    let mut old = old_chunks.next().unwrap_or_default().as_bytes();
    let mut new = new_chunks.next().unwrap_or_default().as_bytes();
    let mut matched = 0;
    while matched < limit {
        let length = old.len().min(new.len()).min(limit - matched);
        let old_tail = &old[old.len() - length..];
        let new_tail = &new[new.len() - length..];
        if old_tail != new_tail {
            return matched
                + old_tail
                    .iter()
                    .rev()
                    .zip(new_tail.iter().rev())
                    .take_while(|(a, b)| a == b)
                    .count();
        }
        matched += length;
        old = &old[..old.len() - length];
        new = &new[..new.len() - length];
        if old.is_empty() {
            let Some(chunk) = old_chunks.next() else {
                return matched;
            };
            old = chunk.as_bytes();
        }
        if new.is_empty() {
            let Some(chunk) = new_chunks.next() else {
                return matched;
            };
            new = chunk.as_bytes();
        }
    }
    matched
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sync_handles_different_rope_chunks_and_shared_utf8_bytes() {
        let text = format!(
            "{}甲😀丙{}",
            "段落 😀 text\n\n".repeat(150),
            "尾段\n\n".repeat(150)
        );
        let mut source = DocEditor::new(&text, None);
        let mut preview = DocEditor::new(&text, None);
        preview.set_readonly(true);
        for (old, new) in [("甲😀丙", "乙😺丙"), ("段落", "新的段落"), ("尾段", "")]
        {
            let text = source.text();
            let at = text.find(old).unwrap();
            source.replace_range(at..at + old.len(), new);
            preview.sync_text_from(&source);
            assert_eq!(preview.text(), source.text());
            assert!(preview.engine.readonly);
            assert_eq!(preview.engine.stats.1, 0, "局部修改应保留局部重解析");
        }
        source.undo();
        source.undo();
        preview.sync_text_from(&source);
        assert_eq!(preview.text(), source.text());
    }
}
