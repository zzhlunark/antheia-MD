//! 图片附件的存放策略（对齐 Typora「插入本地图片时」的三档设置）。
//!
//! ## 为什么值得做成可配
//!
//! 三种策略对应三种真实工作流，没有一种能通吃：
//!
//! | 策略 | 适合 |
//! |---|---|
//! | `./`（文档同目录） | 单文件分发；一两张图的随笔 |
//! | `./assets`（同名子目录） | 目录干净，图片集中，本项目原来的行为 |
//! | `./${filename}.assets`（每篇一个） | 导出/打包一篇连带一个文件夹；删文档时图一起删 |
//!
//! Typora 把它做成了设置项，因为它确实是「每个人不一样」的选择。
//!
//! ## 本模块只算路径，不碰文件系统
//!
//! 目录创建、写盘、撞名处理都在调用方（`editor::insert_clipboard_image`）。
//! 这样这里的每个分支都能进单元测试 —— 而路径拼接恰恰是最容易出错、
//! 又最不该靠人工点几下验证的部分。

use std::path::{Path, PathBuf};

/// 图片存放位置。
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum ImageLocation {
    /// 文档同目录
    SameFolder,
    /// 文档同目录下的 `assets/`
    #[default]
    AssetsFolder,
    /// 文档同目录下的 `<文档名>.assets/`（每篇一个）
    PerDocument,
}

impl ImageLocation {
    /// 从设置里的字符串恢复。认不出来就用默认值 —— 配置文件被手改坏了
    /// 也不该让程序起不来。
    pub fn from_key(key: &str) -> Self {
        match key {
            "same" => Self::SameFolder,
            "per-doc" => Self::PerDocument,
            _ => Self::AssetsFolder,
        }
    }

    /// 存回设置里的字符串。
    pub fn key(self) -> &'static str {
        match self {
            Self::SameFolder => "same",
            Self::AssetsFolder => "assets",
            Self::PerDocument => "per-doc",
        }
    }

    /// 这张图应当落在哪个目录，以及 Markdown 里要写的相对前缀。
    ///
    /// `doc_path` 是文档的绝对路径。返回 `(目录, 相对前缀)`，其中
    /// 相对前缀不带结尾斜杠（同目录时为空串）。
    ///
    /// 文档还没保存（没有路径）时返回 `None` —— 没有基准目录就没法
    /// 算相对路径，此时应当提示用户先保存。
    pub fn resolve(self, doc_path: &Path) -> Option<(PathBuf, String)> {
        // `Path::new("a.md").parent()` 返回 `Some("")` 而不是 `None`，
        // 所以不能只判 None。空父目录等于「没有基准目录」，同样算不出来。
        let parent = doc_path.parent().filter(|p| !p.as_os_str().is_empty())?;
        match self {
            Self::SameFolder => Some((parent.to_path_buf(), String::new())),
            Self::AssetsFolder => Some((parent.join("assets"), "assets/".to_string())),
            Self::PerDocument => {
                // 文档名去掉扩展名：`笔记.md` → `笔记.assets`
                let stem = doc_path
                    .file_stem()
                    .map(|s| s.to_string_lossy().to_string())
                    .filter(|s| !s.is_empty())?;
                let folder = format!("{stem}.assets");
                Some((parent.join(&folder), format!("{folder}/")))
            }
        }
    }
}

/// 生成一个不与既有文件冲突的绝对路径。
///
/// 文件名是 `image-<毫秒>.<ext>`，撞名（同一毫秒粘两次同一张图）就
/// 递增后缀。粘贴两次就是两张图，绝不互相覆盖。
///
/// 写成「纯函数 + 注入 exists 判定」是为了能在测试里精确控制撞名，
/// 不用真去建文件。
pub fn unique_path<F>(dir: &Path, stem: &str, ext: &str, exists: F) -> PathBuf
where
    F: Fn(&Path) -> bool,
{
    let mut file = dir.join(format!("{stem}.{ext}"));
    let mut n = 1u32;
    while exists(&file) {
        file = dir.join(format!("{stem}-{n}.{ext}"));
        n += 1;
        // 十万个重名说明有别的 bug，别无限转下去
        if n > 100_000 {
            break;
        }
    }
    file
}

/// 把绝对路径转成写进 Markdown 的相对路径（用 `/` 分隔）。
///
/// Markdown 惯例用正斜杠，而 Windows 的 `Path` 用反斜杠 —— 直接
/// `to_string_lossy()` 会写出 `assets\a.png`，在别的编辑器、静态站点
/// 生成器里全是坏链。
pub fn markdown_path(prefix: &str, file_name: &str) -> String {
    if prefix.is_empty() {
        file_name.to_string()
    } else {
        format!("{}/{}", prefix.trim_end_matches('/'), file_name)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn doc() -> PathBuf {
        PathBuf::from("/home/u/笔记/我的文档.md")
    }

    #[test]
    fn same_folder_has_no_prefix() {
        let (dir, prefix) = ImageLocation::SameFolder.resolve(&doc()).unwrap();
        assert_eq!(dir, PathBuf::from("/home/u/笔记"));
        assert_eq!(prefix, "");
    }

    #[test]
    fn assets_folder_uses_a_fixed_subdir() {
        let (dir, prefix) = ImageLocation::AssetsFolder.resolve(&doc()).unwrap();
        assert_eq!(dir, PathBuf::from("/home/u/笔记/assets"));
        assert_eq!(prefix, "assets/");
    }

    /// 每篇一个目录：目录名是文档名 + `.assets`，扩展名要去掉。
    #[test]
    fn per_document_uses_the_file_stem() {
        let (dir, prefix) = ImageLocation::PerDocument.resolve(&doc()).unwrap();
        assert_eq!(dir, PathBuf::from("/home/u/笔记/我的文档.assets"));
        assert_eq!(prefix, "我的文档.assets/");
    }

    /// 没有父目录的路径（相对文件名）算不出来 —— 必须先保存。
    #[test]
    fn a_path_without_a_parent_resolves_to_none() {
        assert!(ImageLocation::SameFolder.resolve(Path::new("a.md")).is_none());
    }

    #[test]
    fn keys_roundtrip() {
        for loc in [
            ImageLocation::SameFolder,
            ImageLocation::AssetsFolder,
            ImageLocation::PerDocument,
        ] {
            assert_eq!(ImageLocation::from_key(loc.key()), loc);
        }
        // 认不出来的值回落到默认
        assert_eq!(ImageLocation::from_key("乱写的"), ImageLocation::AssetsFolder);
        assert_eq!(ImageLocation::from_key(""), ImageLocation::AssetsFolder);
    }

    /// 撞名时递增后缀。
    #[test]
    fn a_taken_name_gets_a_suffix() {
        let dir = Path::new("/x");
        // 前两个被占
        let taken = |p: &Path| {
            let s = p.file_name().unwrap().to_string_lossy().to_string();
            s == "image-1.png" || s == "image-1-1.png"
        };
        let p = unique_path(dir, "image-1", "png", taken);
        assert_eq!(p, PathBuf::from("/x/image-1-2.png"));
    }

    #[test]
    fn a_free_name_is_used_as_is() {
        let p = unique_path(Path::new("/x"), "image-9", "jpg", |_| false);
        assert_eq!(p, PathBuf::from("/x/image-9.jpg"));
    }

    /// 写进 Markdown 的必须是正斜杠。
    #[test]
    fn markdown_paths_use_forward_slashes() {
        assert_eq!(markdown_path("assets/", "a.png"), "assets/a.png");
        assert_eq!(markdown_path("", "a.png"), "a.png");
        assert_eq!(markdown_path("笔记.assets/", "a.png"), "笔记.assets/a.png");
        // 前缀漏写结尾斜杠也要能拼对
        assert_eq!(markdown_path("assets", "a.png"), "assets/a.png");
    }
}
