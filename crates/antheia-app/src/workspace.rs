//! 文件夹树（BACKLOG S6）。
//!
//! ## 为什么是「摊平成一个可见行列表」而不是递归渲染
//!
//! 侧栏是 `uniform_list`（虚拟列表）：它要求**等高的行**、并且按**下标**
//! 取行。递归地建一棵元素树会把「只建可见行」这个前提破坏掉 ——
//! 几千个文件的笔记库一打开就得全量建树。
//!
//! 所以这里把树**摊平**成 `Vec<FileRow>`：每项是「文件」或「目录」，
//! 带一个缩进层级；折叠的目录整段不出现。渲染层拿到的还是一个平表，
//! 虚拟化照旧生效。
//!
//! ## 折叠状态存在哪儿
//!
//! `Editor::collapsed_dirs`（相对根的路径集合）。存路径而不是下标：
//! 下标会随文件增删漂移，而用户折叠的是「那个目录」。

use std::path::{Path, PathBuf};

/// 树里的一行。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum FileRow {
    /// 一个目录。`path` 是相对根的路径。
    Dir {
        path: PathBuf,
        name: String,
        depth: usize,
        collapsed: bool,
    },
    /// 一个文档。`path` 是相对根的路径。
    File {
        path: PathBuf,
        name: String,
        depth: usize,
    },
}

impl FileRow {
    pub(crate) fn depth(&self) -> usize {
        match self {
            FileRow::Dir { depth, .. } | FileRow::File { depth, .. } => *depth,
        }
    }

    /// 测试专用：树形测试只断言可见行的名字。
    #[cfg(test)]
    pub(crate) fn name(&self) -> &str {
        match self {
            FileRow::Dir { name, .. } | FileRow::File { name, .. } => name,
        }
    }

    pub(crate) fn path(&self) -> &Path {
        match self {
            FileRow::Dir { path, .. } | FileRow::File { path, .. } => path,
        }
    }
}

/// 把相对路径的平表摊成一棵树，再按折叠状态展开成可见行。
///
/// `files` 必须是**相对同一个根**的路径（`refresh_sidebar` 保证了这点）。
/// 空路径（根目录本身）不产生行。
///
/// 同层目录按名字排在前面；文件保留 `files` 中的显示顺序。
pub(crate) fn visible_rows(
    files: &[PathBuf],
    collapsed: &std::collections::HashSet<PathBuf>,
) -> Vec<FileRow> {
    // 先收集「有哪些目录」，连同它们的父目录一起（中间层也要出现）
    let mut dirs: std::collections::HashSet<PathBuf> = std::collections::HashSet::new();
    for f in files {
        let mut cur = f.parent();
        while let Some(d) = cur {
            if d.as_os_str().is_empty() {
                break;
            }
            if !dirs.insert(d.to_path_buf()) {
                // 已经登记过，说明它的祖先也都登记过了
                break;
            }
            cur = d.parent();
        }
    }

    // 按「父目录 → 子项」组织，便于逐层展开
    let mut children: std::collections::HashMap<PathBuf, Vec<PathBuf>> =
        std::collections::HashMap::new();
    for d in &dirs {
        let parent = d.parent().map(|p| p.to_path_buf()).unwrap_or_default();
        children.entry(parent).or_default().push(d.clone());
    }
    for f in files {
        let parent = f.parent().map(|p| p.to_path_buf()).unwrap_or_default();
        children.entry(parent).or_default().push(f.clone());
    }
    for list in children.values_mut() {
        list.sort_by(|a, b| {
            let a_dir = dirs.contains(a);
            let b_dir = dirs.contains(b);
            b_dir.cmp(&a_dir).then_with(|| {
                if a_dir && b_dir {
                    a.to_string_lossy().to_lowercase().cmp(&b.to_string_lossy().to_lowercase())
                } else {
                    std::cmp::Ordering::Equal
                }
            })
        });
    }

    let mut out = Vec::new();
    walk(Path::new(""), 0, &children, &dirs, collapsed, &mut out);
    out
}

fn walk(
    dir: &Path,
    depth: usize,
    children: &std::collections::HashMap<PathBuf, Vec<PathBuf>>,
    dirs: &std::collections::HashSet<PathBuf>,
    collapsed: &std::collections::HashSet<PathBuf>,
    out: &mut Vec<FileRow>,
) {
    let Some(list) = children.get(dir) else {
        return;
    };
    for p in list {
        let name = p
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();
        if dirs.contains(p) {
            let is_collapsed = collapsed.contains(p);
            out.push(FileRow::Dir {
                path: p.clone(),
                name,
                depth,
                collapsed: is_collapsed,
            });
            if !is_collapsed {
                walk(p, depth + 1, children, dirs, collapsed, out);
            }
        } else {
            out.push(FileRow::File {
                path: p.clone(),
                name,
                depth,
            });
        }
    }
}

#[cfg(test)]
mod tree_tests {
    use super::*;
    use std::collections::HashSet;

    fn paths(v: &[&str]) -> Vec<PathBuf> {
        v.iter().map(PathBuf::from).collect()
    }

    fn names(rows: &[FileRow]) -> Vec<String> {
        rows.iter()
            .map(|r| {
                let mark = match r {
                    FileRow::Dir { .. } => "/",
                    FileRow::File { .. } => "",
                };
                format!("{}{mark}", r.name())
            })
            .collect()
    }

    /// 平铺在根下的文件：没有目录行，全是 depth 0。
    #[test]
    fn a_flat_directory_has_no_directory_rows() {
        let rows = visible_rows(&paths(&["a.md", "b.md"]), &HashSet::new());
        assert_eq!(names(&rows), vec!["a.md", "b.md"]);
        assert!(rows.iter().all(|r| r.depth() == 0));
    }

    /// 子目录里的文件要能看见，且带一层缩进。
    #[test]
    fn nested_files_appear_under_their_directory() {
        let rows = visible_rows(&paths(&["sub/b.md"]), &HashSet::new());
        assert_eq!(names(&rows), vec!["sub/", "b.md"]);
        assert_eq!(rows[0].depth(), 0);
        assert_eq!(rows[1].depth(), 1);
    }

    /// 折叠目录整段消失 —— 不只是目录行，连同里面的文件。
    #[test]
    fn collapsing_a_directory_hides_its_whole_subtree() {
        let files = paths(&["sub/b.md", "sub/deep/c.md", "top.md"]);
        let mut collapsed = HashSet::new();
        collapsed.insert(PathBuf::from("sub"));
        let rows = visible_rows(&files, &collapsed);
        assert_eq!(names(&rows), vec!["sub/", "top.md"]);
    }

    /// 同一层里**目录在前、文件在后** —— 与资源管理器一致。
    #[test]
    fn directories_sort_before_files_within_a_level() {
        let rows = visible_rows(&paths(&["a.md", "zzz/b.md", "b.md"]), &HashSet::new());
        assert_eq!(names(&rows), vec!["zzz/", "b.md", "a.md", "b.md"]);
        // 上面这个断言读起来别扭：`zzz/` 在最前（目录优先），
        // 然后才是根下的两个文件（b.md、a.md 按名字排）。
        let row_names: Vec<&str> = rows.iter().map(|r| r.name()).collect();
        assert_eq!(row_names[0], "zzz", "目录应排在最前");
    }

    /// 中间层目录即使没有被直接列出，也必须出现 —— 否则文件无处挂靠。
    #[test]
    fn intermediate_directories_are_synthesized() {
        let rows = visible_rows(&paths(&["a/b/c/d.md"]), &HashSet::new());
        let dirs: Vec<&str> = rows
            .iter()
            .filter_map(|r| match r {
                FileRow::Dir { name, .. } => Some(name.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(dirs, vec!["a", "b", "c"]);
    }

    /// 空输入不产生任何行。
    #[test]
    fn no_files_means_no_rows() {
        assert!(visible_rows(&[], &HashSet::new()).is_empty());
    }
}
