//! 递归列举：嵌套目录、相对路径、跳过噪声目录与非 Markdown 文件；行尾检测 / 归一化 / 还原。

use super::*;

/// 在临时目录里搭一棵小树，跑完自动清掉。
struct Tree(std::path::PathBuf);

impl Tree {
    fn new(tag: &str) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "antheia-tree-{tag}-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        Tree(dir)
    }

    fn file(&self, rel: &str) {
        let p = self.0.join(rel);
        if let Some(parent) = p.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(&p, "# x\n").unwrap();
    }
}

impl Drop for Tree {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// 递归要能看到子目录里的文档 —— 这正是 S6 要修的东西。
#[test]
fn nested_markdown_is_found() {
    let t = Tree::new("nested");
    t.file("a.md");
    t.file("sub/b.md");
    t.file("sub/deep/c.md");
    let got = list_markdown_files_recursive(&t.0);
    let mut got: Vec<String> = got
        .iter()
        .map(|p| p.to_string_lossy().replace('\\', "/"))
        .collect();
    got.sort();
    assert_eq!(got, vec!["a.md", "sub/b.md", "sub/deep/c.md"]);
}

/// 返回的是**相对路径**：绝对路径前缀对树形展示是纯噪声。
#[test]
fn paths_are_relative_to_the_root() {
    let t = Tree::new("rel");
    t.file("sub/b.md");
    let got = list_markdown_files_recursive(&t.0);
    assert_eq!(got.len(), 1);
    assert!(!got[0].is_absolute(), "应是相对路径：{:?}", got[0]);
    assert_eq!(got[0], std::path::Path::new("sub").join("b.md"));
}

/// `.git` / `node_modules` 这类目录一律不进。
///
/// 这一条是性能与噪声的双重护栏：一个前端项目的 `node_modules`
/// 有几万个文件，进去就卡死，搜出来还全是许可证。
#[test]
fn noise_directories_are_skipped() {
    let t = Tree::new("skip");
    t.file("keep.md");
    for noisy in ["node_modules", "target", ".git", ".obsidian"] {
        t.file(&format!("{noisy}/README.md"));
    }
    let got = list_markdown_files_recursive(&t.0);
    assert_eq!(got, vec![std::path::PathBuf::from("keep.md")]);
}

/// 非 Markdown 文件不收。
#[test]
fn non_markdown_files_are_ignored() {
    let t = Tree::new("ext");
    t.file("a.md");
    t.file("b.txt");
    t.file("c.png");
    let got = list_markdown_files_recursive(&t.0);
    assert_eq!(got, vec![std::path::PathBuf::from("a.md")]);
}

/// 扩展名大小写不敏感 —— `.MD` 也是 Markdown。
#[test]
fn extension_case_does_not_matter() {
    let t = Tree::new("case");
    t.file("UPPER.MD");
    t.file("mixed.Markdown");
    assert_eq!(list_markdown_files_recursive(&t.0).len(), 2);
}

/// CRLF：读入归一化成 LF，保存按检测到的行尾还原 —— 字节级往返。
/// 这是 P3「CRLF 被当控制字形排进去」的根治：`\r` 根本不进内存。
#[test]
fn eol_detect_normalize_apply_round_trip() {
    let original = "第一行\r\n第二行\r\n";
    assert_eq!(Eol::detect(original), Eol::Crlf);
    let normalized = Eol::normalize(original);
    assert_eq!(normalized, "第一行\n第二行\n");
    assert_eq!(Eol::Crlf.apply(&normalized), original);

    // LF 文件零变化
    let lf = "a\nb\n";
    assert_eq!(Eol::detect(lf), Eol::Lf);
    assert_eq!(Eol::normalize(lf), lf);
    assert_eq!(Eol::Lf.apply(lf), lf);

    // 孤立 \r（剪贴板 / 老 Mac 残留）也归一化，不留行中 \r
    assert_eq!(Eol::normalize("a\rb\nc\r\n"), "a\nb\nc\n");

    // 编码×行尾的组合往返：UTF-16LE 的 CRLF 文件也要原样写回
    let mut bytes = vec![0xFF, 0xFE];
    for u in "# 标题\r\n\r\n正文\r\n".encode_utf16() {
        bytes.extend_from_slice(&u.to_le_bytes());
    }
    let (text, enc) = decode(&bytes);
    assert_eq!(enc, Encoding::Utf16Le);
    let eol = Eol::detect(&text);
    assert_eq!(eol, Eol::Crlf);
    let normalized = Eol::normalize(&text);
    let restored = Eol::Crlf.apply(&normalized);
    let mut rewritten = vec![0xFF, 0xFE];
    for u in restored.encode_utf16() {
        rewritten.extend_from_slice(&u.to_le_bytes());
    }
    assert_eq!(rewritten, bytes);
}

/// read_text 的归一化对真实文件生效：文本不含 \r，行尾单独报告。
#[test]
fn read_text_normalizes_crlf_and_reports_eol() {
    let dir = std::env::temp_dir().join("antheia-io-eol-test");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("crlf.md");
    std::fs::write(&path, "# 标题\r\n正文\r\n").unwrap();
    let (text, enc, eol) = read_text(&path).unwrap();
    assert_eq!(enc, Encoding::Utf8);
    assert_eq!(eol, Eol::Crlf);
    assert!(!text.contains('\r'));
    assert_eq!(text, "# 标题\n正文\n");
    std::fs::remove_file(&path).ok();
}
