//! 文件层：打开、保存、另存、重命名、删除、导出，以及外部改动监视。
//!
//! ## 为什么这一组单独收拢
//!
//! 它们全部**碰文件系统**，而编辑器内核对磁盘一无所知 —— 这条边界是
//! 项目的纪律（`crates/antheia-doc` 里没有任何 `std::fs`）。把这一组
//! 圈出来，`mod.rs` 剩下的部分就是纯粹的「内存里怎么编辑」。
//!
//! ## 保存的三条不变式
//!
//! 1. **写盘期间不清 `dirty`** —— 用户可能在写的同时继续敲字，
//!    那几个字还没落盘，清了就永远存不下去。靠 `revision` 判断
//!    「写下去的是不是当前内容」。
//! 2. **切了文档就丢弃结果** —— `document_epoch` 一变，回来的是
//!    上一份文档的写入结果，必须丢掉，否则会把新文档标成已保存。
//! 3. **失败必须让用户看见** —— 静默失败等于丢数据。所以走 toast
//!    的 `Error` 分支（不自动消失），而不是只把图标变红。

use super::*;
use crate::text_field::TextField;

mod dialogs;
mod export_recovery;
mod open;
mod rename;
mod save;
mod workspace;

pub(super) struct FileRename {
    pub(super) path: PathBuf,
    pub(super) field: Entity<TextField>,
    /// 输入框里是完整文件名（显示扩展名时），否则只有主文件名。
    full_name: bool,
    _blur: gpui::Subscription,
}

/// 删除前留下的字节快照：提示条「撤销」把它原样写回原路径。
pub(crate) struct DeletedFile {
    pub(crate) path: PathBuf,
    bytes: Vec<u8>,
    /// 删的是当前文档时记下文档代次：撤销时代次未变才把路径接回来。
    current_epoch: Option<u64>,
}

/// 重命名的目标路径。`full_name` 时输入就是完整文件名；否则只编辑
/// stem，原扩展名不是输入内容，也不能被输入内容替换。
fn rename_destination(target: &std::path::Path, typed: &str, full_name: bool) -> PathBuf {
    if full_name {
        return target.with_file_name(typed);
    }
    let mut name = typed.to_string();
    if let Some(ext) = target.extension() {
        name.push('.');
        name.push_str(&ext.to_string_lossy());
    }
    target.with_file_name(name)
}

/// 输入框初始内容与预选区间：显示扩展名时给完整文件名、只选中主文件名
/// （Typora / 资源管理器的习惯）；不显示扩展名时只给主文件名、全选。
fn rename_seed(path: &std::path::Path, full_name: bool) -> (String, std::ops::Range<usize>) {
    let stem = path
        .file_stem()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();
    if !full_name {
        let len = stem.len();
        return (stem, 0..len);
    }
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_default();
    (name, 0..stem.len())
}

/// 必须在改名前取身份：改名后旧路径已经无法再 canonicalize。
pub(super) fn file_identity(path: &std::path::Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

#[cfg(test)]
mod external_write_tests;
