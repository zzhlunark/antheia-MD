//! 同步增量解析：改动后立刻得到与全文解析相同的结构。

use std::ops::Range;
use std::sync::Arc;

use antheia_md::Markdown;
use antheia_text::{Applied, Buffer};

/// 按一次改动更新解析结果：先试局部重解析，接不住就全文解析。返回是否走了局部路径。
pub(crate) fn reparse(parsed: &mut Arc<Markdown>, buffer: &Buffer, applied: &Applied) -> bool {
    let rope = buffer.rope();
    let len = buffer.len();
    let line_of_byte = |b: usize| rope.byte_to_line(b.min(len));
    let slice = |r: Range<usize>| buffer.slice(r).into_owned();
    let doc = Arc::make_mut(parsed);
    // 挨着公式块、pandoc 表格这类会改动块边界的地方，局部重解析自己会退回全文解析。
    let local = doc.reparse_local(
        (applied.old.clone(), applied.new.clone()),
        (len, usize::MAX),
        line_of_byte,
        slice,
    );
    if !local {
        *doc = full(buffer);
    }
    local
}

/// 全文解析。块之间多出的空行解析成空段落：光标在可编辑视图里要能停在上面。
pub(crate) fn full(buffer: &Buffer) -> Markdown {
    let text = buffer.text();
    antheia_md::parse(&text).with_blank_lines(&text)
}
