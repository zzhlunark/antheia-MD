//! antheia-doc 单元测试，按主题分文件；`doc()` 是各文件共用的构造器。

use super::*;

fn doc(src: &str) -> Document {
    Document::new(src, LayoutParams::default())
}

mod editing;
mod footnote_jump;
mod fuzz;
mod geometry;
mod incremental_property;
mod lead_markers;
mod light_edit;
mod markers;
mod outline;
mod parse_diag;
mod scroll;
mod table_delete_guard;
mod tail_blank_regression;
mod view_mode;
mod wrap_height;
