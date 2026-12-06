//! 目录列举与文件操作：Markdown 文件识别、递归列举（跳过噪声目录、限深限量）、重命名与删除。

use super::*;

/// 目录下一层的 Markdown 文件（只这一层，用于平铺列表）。
pub fn list_markdown_files(dir: &Path) -> Vec<PathBuf> {
    let Ok(rd) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in rd.flatten() {
        let p = entry.path();
        if p.is_dir() {
            continue;
        }
        if is_markdown_path(&p) {
            out.push(p);
        }
    }
    out.sort();
    out
}

/// 这个路径是不是 Markdown 文档（按扩展名）。
pub fn is_markdown_path(p: &Path) -> bool {
    p.extension()
        .and_then(|e| e.to_str())
        .map(|e| {
            let e = e.to_ascii_lowercase();
            e == "md" || e == "markdown" || e == "mdown" || e == "mkd"
        })
        .unwrap_or(false)
}

/// 递归遍历时**一律不进**的目录名。
///
/// 这些目录里几乎不可能有用户想看的 Markdown，但会有几万个文件：
/// 一个前端项目的 `node_modules` 就能让「打开文件夹」卡十几秒，
/// 而且搜索结果全是许可证和 README 噪声。
///
/// 判据是「**工具生成的、用户不会手写笔记的地方**」，不是「看起来像
/// 无关内容」。所以 `docs/`、`notes/` 这类常见笔记目录不在名单里 ——
/// 那恰恰是用户要搜的。
pub(crate) const SKIP_DIR_NAMES: &[&str] = &[
    ".git",
    ".hg",
    ".svn",
    "node_modules",
    "target",
    "dist",
    "build",
    ".venv",
    "venv",
    "__pycache__",
    ".idea",
    ".vscode",
    ".next",
    ".cache",
];

/// 递归遍历的深度上限。
///
/// 防的是**符号链接成环**（`a/b -> a`）：`read_dir` 会跟着链接一路走下去，
/// 没有上限就是无限循环 + 无限内存。深度 24 远超正常笔记的嵌套。
pub(crate) const MAX_DEPTH: usize = 24;

/// 递归遍历时默认最多收集多少个文件。
///
/// 「打开文件夹」是给普通用户用的，不是给巨型仓库用的。超过就截断 ——
/// 界面上有自己的提示，比卡死强。
pub const MAX_RECURSIVE_FILES: usize = 5000;

/// 遍历过程中是否该跳过这个目录。
pub(crate) fn should_skip_dir(name: &str) -> bool {
    // 以 `.` 开头的一律跳过：`.git`、`.obsidian`、`.trash` …… 都是工具的
    // 私有目录。用户的笔记不会叫 `.xxx`。
    name.starts_with('.') || SKIP_DIR_NAMES.iter().any(|s| s.eq_ignore_ascii_case(name))
}

/// 递归收集 `dir` 下所有 Markdown 文件，返回**相对 `dir` 的路径**。
///
/// 返回相对路径而不是绝对路径：树形展示、搜索结果标题都只需要相对的
/// 那一段，而绝对路径前缀在这里是纯噪声（还很长）。
///
/// 目录按名字排序、文件排在目录之后 —— 和文件管理器的习惯一致。
pub fn list_markdown_files_recursive(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    collect_recursive(dir, Path::new(""), 0, &mut out);
    out
}

pub(crate) fn collect_recursive(dir: &Path, rel: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    if depth > MAX_DEPTH || out.len() >= MAX_RECURSIVE_FILES {
        return;
    }
    let Ok(rd) = fs::read_dir(dir) else {
        return;
    };
    // `read_dir` 顺序由文件系统给，不稳定 —— 先收集再排序，否则同样的
    // 目录两次打开顺序可能不同
    let mut entries: Vec<_> = rd.flatten().map(|e| e.path()).collect();
    entries.sort();
    for p in entries {
        if out.len() >= MAX_RECURSIVE_FILES {
            return;
        }
        let Some(name) = p.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        // `is_dir()` 会跟随符号链接；链接成环由 `depth` 兜住
        if p.is_dir() {
            if should_skip_dir(name) {
                continue;
            }
            collect_recursive(&p, &rel.join(name), depth + 1, out);
        } else if is_markdown_path(&p) {
            out.push(rel.join(name));
        }
    }
}

/// 重命名 / 移动一个文件。**另一个目标已存在时直接报错**，绝不覆盖 ——
/// 覆盖写丢的是别人的文档，这种错误不可恢复；同一文件仅改大小写不在此列。
///
/// Windows 上目标被杀软 / 别的编辑器占用时，`fs::rename` 会失败；
/// 错误原样上抛，由调用方展示成可读的提示。
pub fn rename_file(from: &Path, to: &Path) -> std::io::Result<()> {
    if to.exists() {
        // Windows 上仅改大小写时，`to` 与 `from` 指向同一个现有文件；
        // 只有这种情况可以继续改名，另一个真实目标仍绝不能覆盖。
        let same_file = fs::canonicalize(from)
            .ok()
            .zip(fs::canonicalize(to).ok())
            .is_some_and(|(from, to)| from == to);
        if !same_file {
            return Err(std::io::Error::new(
                std::io::ErrorKind::AlreadyExists,
                format!("目标已存在：{}", to.display()),
            ));
        }
    }
    fs::rename(from, to)
}

/// 删除一个文件。失败时（最常见的是 Windows 文件占用）错误原样上抛。
pub fn delete_file(path: &Path) -> std::io::Result<()> {
    fs::remove_file(path)
}
