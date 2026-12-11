//! 侧栏文件的右键操作：打开、重命名（就地编辑）、创建副本、复制路径、在资源管理器中显示、
//! 历史版本、删除（先确认，移到回收站）。已打开的文件改名或删除后，标签跟着更新。

use std::path::{Path, PathBuf};


use super::Workbench;
use super::confirm::Confirm;

/// 文件菜单里的一项。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum FileAct {
    Open,
    Rename,
    Duplicate,
    CopyPath,
    Reveal,
    History,
    Delete,
}

impl FileAct {
    pub const ALL: &[Option<FileAct>] = &[
        Some(FileAct::Open),
        None,
        Some(FileAct::Rename),
        Some(FileAct::Duplicate),
        Some(FileAct::CopyPath),
        Some(FileAct::Reveal),
        None,
        Some(FileAct::History),
        None,
        Some(FileAct::Delete),
    ];

    pub fn info(self) -> (&'static str, &'static str, &'static str) {
        match self {
            FileAct::Open => ("打开", "file-text", ""),
            FileAct::Rename => ("重命名", "pen-line", ""),
            FileAct::Duplicate => ("创建副本", "copy", ""),
            FileAct::CopyPath => ("复制路径", "clipboard", ""),
            FileAct::Reveal => ("在资源管理器中显示", "folder-open", ""),
            FileAct::History => ("历史版本", "history", ""),
            FileAct::Delete => ("删除", "trash-2", ""),
        }
    }
}

/// 就地重命名：哪个文件、输入框。
pub(crate) struct Renaming {
    pub path: PathBuf,
    pub name: String,
}

impl Workbench {
    pub(crate) fn run_file_act(&mut self, act: FileAct, path: PathBuf) {
        match act {
            FileAct::Open => self.open_path(path),
            FileAct::Rename => {
                let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                self.renaming = Some(Renaming { path, name });
            }
            FileAct::Duplicate => {
                match duplicate(&path) {
                    Ok(_) => self.side_files.invalidate(),
                    Err(e) => self.toast(format!("无法创建副本：{e}")),
                }
            }
            FileAct::CopyPath => {
                cpui::clipboard::set_text(&antheia_io::display_path(&path));
                self.toast("已复制路径");
            }
            FileAct::Reveal => crate::platform::reveal(&path),
            FileAct::History => self.open_history(path),
            FileAct::Delete => self.ask_delete(path),
        }
    }

    /// 改名框里按了 Enter。
    pub(crate) fn commit_rename(&mut self) {
        let Some(r) = self.renaming.take() else { return };
        let name = r.name.trim().to_string();
        self.finish_rename(&r.path, &name);
        self.focus_editor();
    }

    fn finish_rename(&mut self, from: &Path, name: &str) {
        let to = match rename_target(from, name) {
            Ok(Some(to)) => to,
            Ok(None) => return,
            Err(msg) => return self.toast(msg),
        };
        if let Err(e) = std::fs::rename(from, &to) {
            return self.toast(format!("无法重命名：{e}"));
        }
        self.side_files.invalidate();
        let post = self.post();
        crate::history::moved(from, &to, move |error| post(super::Job::Toast(error)));
        self.retarget_tabs(from, Some(&to));
        let old = antheia_io::plain_path(from).to_string_lossy().into_owned();
        let new = antheia_io::plain_path(&to).to_string_lossy().into_owned();
        for r in &mut self.settings.recent {
            if r.path == old {
                r.path = new.clone();
            }
        }
        self.save_settings();
    }

    fn ask_delete(&mut self, path: PathBuf) {
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let mut c = Confirm::new(&format!("删除「{name}」？"), "文件会移到回收站，需要时可以还原。", "删除", move |w, _| match antheia_io::trash(&path) {
            Ok(()) => {
                w.retarget_tabs(&path, None);
                w.side_files.invalidate();
                let key = antheia_io::plain_path(&path).to_string_lossy().into_owned();
                w.settings.recent.retain(|r| r.path != key);
                w.save_settings();
                w.toast("已移到回收站");
            }
            Err(e) => w.toast(format!("删除失败：{e}")),
        });
        c.danger = true;
        self.ask(c);
    }

    fn retarget_tabs(&mut self, from: &Path, to: Option<&Path>) {
        for tab in &mut self.tabs {
            if tab.editor.path.as_deref() != Some(from) {
                continue;
            }
            tab.watcher = to.and_then(|p| antheia_io::FileWatcher::watch(p).ok());
            tab.editor.path = to.map(Path::to_path_buf);
            tab.editor.engine.set_doc_path(to.map(Path::to_path_buf));
        }
    }
}

/// 新名字对应的路径。没改时为 `Ok(None)`；名字不合法或已有同名文件时给出原因。
pub(crate) fn rename_target(from: &Path, name: &str) -> Result<Option<PathBuf>, String> {
    if name.is_empty() {
        return Err("文件名不能为空".into());
    }
    if name.chars().any(|c| matches!(c, '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|')) || name.ends_with(['.', ' ']) {
        return Err("文件名不能包含 \\ / : * ? \" < > |，也不能以点或空格结尾".into());
    }
    let mut name = name.to_string();
    // 用户删掉了扩展名：补回原来的。
    if Path::new(&name).extension().is_none()
        && let Some(ext) = from.extension()
    {
        name = format!("{name}.{}", ext.to_string_lossy());
    }
    let to = from.with_file_name(&name);
    if to == from {
        return Ok(None);
    }
    // 只改大小写时 Windows 认为是同一个文件，允许。
    let same = to.to_string_lossy().to_lowercase() == from.to_string_lossy().to_lowercase();
    if to.exists() && !same {
        return Err(format!("已有名为「{name}」的文件"));
    }
    Ok(Some(to))
}

/// 在同一目录复制一份，名字后加「副本」。
pub(crate) fn duplicate(path: &Path) -> std::io::Result<PathBuf> {
    let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let ext = path.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
    let mut n = 1;
    let target = loop {
        let name = if n == 1 { format!("{stem} 副本{ext}") } else { format!("{stem} 副本 {n}{ext}") };
        let p = path.with_file_name(name);
        if !p.exists() {
            break p;
        }
        n += 1;
    };
    std::fs::copy(path, &target)?;
    Ok(target)
}
