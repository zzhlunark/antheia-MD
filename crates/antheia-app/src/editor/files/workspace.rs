//! 工作区：打开 / 关闭文件夹。

use super::*;

impl Editor {
    /// 打开一个文件夹作为工作区（BACKLOG S6）。
    ///
    /// 打开之后：
    ///
    /// * 侧栏「文件」tab 变成**树**，列出整棵目录树里的 Markdown；
    /// * Ctrl+P 快速打开也扫整棵树。
    ///
    /// 不改变当前打开的文档 —— 「打开文件夹」是**加一个浏览范围**，
    /// 不是「切换工作目录并把当前文档关掉」。用户经常是「我正在写 A，
    /// 顺手把整个笔记库挂上」。
    pub(crate) fn open_workspace(&mut self, root: std::path::PathBuf, cx: &mut Context<Self>) {
        if !root.is_dir() {
            self.show_toast(
                format!("不是文件夹：{}", root.display()),
                ToastKind::Error,
                cx,
            );
            return;
        }
        self.workspace_root = Some(root.clone());
        self.file_rename = None;
        self.collapsed_dirs.clear();
        self.sidebar_tab = SidebarTab::Files;
        self.sidebar_cursor = None;
        self.refresh_sidebar();
        self.sidebar = true;
        // 真的一个 Markdown 都没有时要说清楚，否则用户看到一片空白
        // 会以为「打开失败了」
        if self.files.is_empty() {
            self.show_toast(
                "这个文件夹里没有 Markdown 文件",
                ToastKind::Info,
                cx,
            );
        } else {
            let n = self.files.len();
            self.show_toast(format!("已打开 {n} 个文档"), ToastKind::Info, cx);
        }
        cx.notify();
    }

    /// 收起工作区，回到「只看当前文档同目录」的行为。
    pub(crate) fn close_workspace(&mut self, cx: &mut Context<Self>) {
        if self.workspace_root.take().is_none() {
            return;
        }
        self.file_rename = None;
        self.collapsed_dirs.clear();
        self.sidebar_cursor = None;
        self.refresh_sidebar();
        cx.notify();
    }

    /// 弹系统对话框让用户挑一个文件夹并打开。
    pub(crate) fn prompt_open_folder(&mut self, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("打开文件夹".into()),
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = picked.await else {
                return; // 取消
            };
            let Some(dir) = paths.into_iter().next() else {
                return;
            };
            this.update(cx, |e, cx| e.open_workspace(dir, cx)).ok();
        })
        .detach();
    }
}
