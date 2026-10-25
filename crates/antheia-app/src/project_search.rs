//! 全项目搜索：在**当前文档所在目录**里搜一组 Markdown 文件。
//!
//! ## 为什么单独一个模块，而不是塞进 `search_panel`
//!
//! 面板里的查找是「在一个 Rope 上找区间」，结果是**绝对字节偏移**；
//! 项目搜索是「在一堆文件里找行」，结果是**文件 + 行号**。
//! 两者共用的只有 `SearchQuery`（正则/大小写/整词的语义），
//! 硬塞进一个结构只会让「现在这份 matches 是哪个坐标系」变得含糊 ——
//! 这个项目已经为坐标系含糊付过代价（CONVENTIONS.md §3）。
//!
//! ## 边界（这个项目不是 IDE）
//!
//! 只收 Markdown 后缀，并且**限文件数与总体量**。理由：这是个 Markdown
//! 编辑器，用户想找的是「我另一个笔记里提过这个吗」，不是「全盘 grep」。
//!
//! ## 递归是**可选的**（BACKLOG S6）
//!
//! 早先这里写死了「不递归」，理由是「递归 + 全后缀会让它在打开一个大
//! 仓库时变成一台扫描仪」。那个担心本身是对的，但结论过头了：
//! 用笔记的人**按文件夹组织**，文档几乎从不放在同一个平铺目录里 ——
//! 不递归等于「项目搜索搜不到自己 90% 的笔记」。
//!
//! 现在两种范围都支持：
//!
//! * 默认（没打开文件夹）仍然只扫同目录 —— 保持原来的轻量行为；
//! * 打开文件夹之后扫整棵树，并跳过 `.git`/`node_modules` 这类噪声
//!   目录（见 `antheia_io::list_markdown_files_recursive`）。
//!
//! 防扫描仪的手段仍然是**上限**（文件数 / 单文件大小 / 命中数），
//! 只是现在上限也管递归这一路。

use std::path::{Path, PathBuf};

use antheia_doc::search::{SearchOptions, SearchQuery};

/// 最多扫多少个文件。超过就停 —— 结果里会标明「已截断」。
///
/// 这个上限是**防止一次搜索卡住界面**的硬保险，不是性能调优：
/// 文本读取在后台线程跑，所以界面不会冻，但一次读 10 万个文件
/// 会让结果变得毫无用处（也没人看得完）。
///
/// 递归范围的文档树可能远大于 400，所以那个上限单独放宽
/// （见 `MAX_SCAN_FILES_TREE`）。
pub const MAX_SCAN_FILES: usize = 400;

/// 递归扫描时的文件数上限。
///
/// 放宽到 2000：笔记库比单个目录大得多，但仍有边界。
/// 文本读取在后台线程，界面不会冻；这个数是「一次搜索最多读多少个
/// 文件」，2000 个典型笔记（几 KB 一个）在 SSD 上是几十毫秒量级。
pub const MAX_SCAN_FILES_TREE: usize = 2000;

/// 单个文件超过这么大就跳过。
///
/// 5 MiB 远超正常 Markdown，但能挡住「目录里躺着一个日志文件」。
/// 跳过而不是截断读：截断读会给出**不完整**的匹配，
/// 而用户没法从结果里看出「这个文件只搜了一半」。
pub const MAX_FILE_BYTES: u64 = 5 * 1024 * 1024;

/// 最多收集多少条命中。够了就停。
pub const MAX_HITS: usize = 500;

/// 一条命中：哪个文件、第几行、行内容、以及命中在该行内的字符区间。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileHit {
    pub path: PathBuf,
    /// 1 起的行号（给人看的）。
    pub line_no: usize,
    /// 这一行的原文（已去掉行尾换行）。
    pub line_text: String,
    /// 命中在 `line_text` 里的 **字符**区间（不是字节 —— `line_text`
    /// 是 `String`，按字符切片才不会在多字节字符中间切开）。
    pub col: std::ops::Range<usize>,
}

/// 一次项目搜索的结果。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ProjectSearchResult {
    pub hits: Vec<FileHit>,
    /// 实际扫了多少个文件（给「0 结果」时区分「没有」和「没扫」）。
    pub scanned: usize,
    /// 因为文件数上限而提前停了。
    pub truncated: bool,
    /// 查询本身无效（正则写错了）。
    pub error: Option<String>,
}

/// 这个后缀要不要搜。
///
/// 只收 Markdown：`.md` / `.markdown` / `.mdx`。大小写不敏感
/// （Windows 上 `.MD` 很常见）。
fn is_markdown(path: &Path) -> bool {
    let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
        return false;
    };
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "md" | "markdown" | "mdx"
    )
}

/// 列出要搜的文件。
///
/// **不递归**（见模块注释）。目录不存在或读不了时返回空表 ——
/// 项目搜索失败不该让调用方还要处理错误，界面上「没有结果」就够
/// 表达「这里找不到」了。
pub fn candidate_files(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut out: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_file() && is_markdown(p))
        .collect();
    // 排序：`read_dir` 的顺序是文件系统给的，不稳定 ——
    // 不排的话同样的搜索两次结果顺序可能不同，看着像 bug。
    out.sort();
    out
}

/// 在文件内容里找命中。
///
/// 单独拆出来是为了能**不碰文件系统**地测：传字符串就行。
pub fn search_text(
    path: &Path,
    text: &str,
    query: &SearchQuery,
    hits: &mut Vec<FileHit>,
) {
    for (i, line) in text.lines().enumerate() {
        if hits.len() >= MAX_HITS {
            return;
        }
        for m in query.matches(line) {
            if hits.len() >= MAX_HITS {
                return;
            }
            // 字节区间 → 字符区间。`line_text` 是 String，
            // 按字节切片会在多字节字符中间切开而 panic。
            let col = byte_to_char_range(line, m.start, m.end);
            hits.push(FileHit {
                path: path.to_path_buf(),
                line_no: i + 1,
                line_text: line.to_string(),
                col,
            });
        }
    }
}

/// 把 `text` 里的字节区间换成字符区间。
///
/// 越界或不在字符边界上时**收缩**到最近的安全位置，而不是 panic ——
/// 正则库保证匹配在字符边界上，但这里多一层防护：搜索功能崩掉
/// 比少一条结果糟得多。
fn byte_to_char_range(text: &str, start: usize, end: usize) -> std::ops::Range<usize> {
    let clamp = |mut b: usize| {
        b = b.min(text.len());
        while b > 0 && !text.is_char_boundary(b) {
            b -= 1;
        }
        b
    };
    let (start, end) = (clamp(start), clamp(end));
    let cs = text[..start].chars().count();
    let ce = text[..end].chars().count();
    cs..ce.max(cs)
}

/// 扫描范围（BACKLOG S6）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SearchScope {
    /// 只扫这个目录下的文件 —— 没打开文件夹时的默认行为。
    Flat,
    /// 扫整棵树（跳过 `.git`/`node_modules` 等噪声目录）。
    Tree,
}

/// 扫一个目录（默认范围：只这一层）。
///
/// 这是**同步**函数，调用方负责放到后台线程（见 `editor.rs` 的
/// `spawn_project_search`）：在 UI 线程上读几百个文件会把界面冻住。
pub fn search_dir(dir: &Path, pattern: &str, options: SearchOptions) -> ProjectSearchResult {
    search_dir_in(dir, pattern, options, SearchScope::Flat)
}

/// 按指定范围扫一个目录。
pub fn search_dir_in(
    dir: &Path,
    pattern: &str,
    options: SearchOptions,
    scope: SearchScope,
) -> ProjectSearchResult {
    let query = match SearchQuery::new(pattern, options) {
        Ok(q) => q,
        Err(err) => {
            return ProjectSearchResult {
                error: Some(err.to_string()),
                ..Default::default()
            };
        }
    };
    let (files, limit) = match scope {
        SearchScope::Flat => (candidate_files(dir), MAX_SCAN_FILES),
        // 递归返回的是**相对路径**，拼回绝对路径再读
        SearchScope::Tree => (
            antheia_io::list_markdown_files_recursive(dir)
                .into_iter()
                .map(|rel| dir.join(rel))
                .collect(),
            MAX_SCAN_FILES_TREE,
        ),
    };
    let mut result = ProjectSearchResult::default();
    for path in files {
        if result.scanned >= limit || result.hits.len() >= MAX_HITS {
            result.truncated = true;
            break;
        }
        // 元数据读不到就跳过这个文件，不中断整次搜索
        let Ok(meta) = std::fs::metadata(&path) else {
            continue;
        };
        if meta.len() > MAX_FILE_BYTES {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(&path) else {
            // 非 UTF-8 或读不了：跳过。用 `from_utf8_lossy` 会把
            // 二进制文件当成一堆替换字符，搜出一堆噪声。
            continue;
        };
        result.scanned += 1;
        search_text(&path, &text, &query, &mut result.hits);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    /// ⚠️ `SearchOptions::default()` 是**全 false**（`derive(Default)`），
    /// 也就是 `case_sensitive: false` —— **不**区分大小写。
    /// 这正是面板里「区分大小写」勾选框的默认状态。
    fn opts() -> SearchOptions {
        SearchOptions::default()
    }

    fn find(text: &str, pattern: &str) -> Vec<FileHit> {
        let q = SearchQuery::new(pattern, opts()).unwrap();
        let mut hits = Vec::new();
        search_text(Path::new("t.md"), text, &q, &mut hits);
        hits
    }

    #[test]
    fn finds_matches_with_line_numbers() {
        let hits = find("alpha\nbeta\nalpha again\n", "alpha");
        assert_eq!(hits.len(), 2);
        assert_eq!(hits[0].line_no, 1);
        assert_eq!(hits[1].line_no, 3, "行号是 1 起的");
        assert_eq!(hits[1].line_text, "alpha again");
    }

    /// 一条命中要能定位到行内**哪一段** —— 否则没法高亮，
    /// 界面上只能显示整行，用户还得自己找。
    #[test]
    fn hit_carries_the_column_range() {
        let hits = find("xx needlexx\n", "needle");
        assert_eq!(hits.len(), 1);
        let h = &hits[0];
        let chars: Vec<char> = h.line_text.chars().collect();
        let got: String = chars[h.col.clone()].iter().collect();
        assert_eq!(got, "needle", "列区间必须正好圈住命中");
    }

    /// **中文**：列区间必须是**字符**下标，不是字节下标。
    ///
    /// 用字节下标去切 `String` 会在多字节字符中间切开而 panic ——
    /// 这个项目是全中文的，这条路径必然被走到。
    #[test]
    fn column_range_is_in_chars_not_bytes() {
        // 「注意」2 字符 / 6 字节，后面「这里有个」4 字符 → 「关键」从字符 6 起
        let hits = find("注意这里有个关键点。\n", "关键");
        assert_eq!(hits.len(), 1);
        let h = &hits[0];
        let chars: Vec<char> = h.line_text.chars().collect();
        let got: String = chars[h.col.clone()].iter().collect();
        assert_eq!(got, "关键", "多字节字符的列区间被算错了");

        // 字符下标 6；若误用字节下标会是 18（6 个汉字 × 3 字节）
        assert_eq!(h.col.start, 6, "「注意这里有个」是 6 个字符");
        assert_eq!(h.col.end, 8);
        // 字节下标与字符下标必须真的不同，否则这个测试证明不了什么
        assert_ne!(h.line_text.find("关键").unwrap(), h.col.start);
    }

    /// 大小写敏感是个**开关**，两种状态都要能正确工作。
    #[test]
    fn respects_case_sensitivity_option() {
        // 默认（全 false）= 不区分大小写 → ALPHA 能被 alpha 命中
        let q = SearchQuery::new("alpha", opts()).unwrap();
        let mut hits = Vec::new();
        search_text(Path::new("t.md"), "ALPHA\n", &q, &mut hits);
        assert_eq!(hits.len(), 1, "默认不区分大小写，应当命中");

        // 打开区分大小写 → 不命中
        let strict = SearchOptions {
            case_sensitive: true,
            ..opts()
        };
        let q = SearchQuery::new("alpha", strict).unwrap();
        let mut hits = Vec::new();
        search_text(Path::new("t.md"), "ALPHA\n", &q, &mut hits);
        assert!(hits.is_empty(), "区分大小写时不该命中");
    }

    /// 正则写错了要**报错**，而不是当成「没有结果」——
    /// 否则用户会以为文档里真的没这个词。
    ///
    /// ⚠️ 必须显式 `regex: true`：默认是按字面量转义的，
    /// 那时 `([unclosed` 只是个普通字符串，根本不会报错。
    #[test]
    fn an_invalid_pattern_reports_an_error() {
        let regex_on = SearchOptions {
            regex: true,
            ..opts()
        };
        let r = search_dir(Path::new("."), "([unclosed", regex_on);
        assert!(r.error.is_some(), "非法正则必须报错");
        assert!(r.hits.is_empty());
    }

    /// 反过来：**没开正则**时 `([unclosed` 是合法字面量查询，
    /// 不该报错（这是「不用正则的人的输入不该被当成语法」）。
    #[test]
    fn a_literal_pattern_with_regex_chars_is_not_an_error() {
        let r = search_dir(Path::new("."), "([unclosed", opts());
        assert!(r.error.is_none(), "没开正则时这是合法的字面量查询");
    }

    /// 只认 Markdown 后缀，大小写不敏感。
    #[test]
    fn only_markdown_files_are_candidates() {
        assert!(is_markdown(Path::new("a.md")));
        assert!(is_markdown(Path::new("a.MD")), "Windows 上 .MD 很常见");
        assert!(is_markdown(Path::new("a.markdown")));
        assert!(is_markdown(Path::new("a.mdx")));
        assert!(!is_markdown(Path::new("a.txt")));
        assert!(!is_markdown(Path::new("a.rs")));
        assert!(!is_markdown(Path::new("noext")));
    }

    /// 目录不存在时返回空表，不 panic。
    #[test]
    fn a_missing_directory_yields_nothing() {
        let r = search_dir(Path::new("Z:\\definitely\\not\\here"), "x", opts());
        assert!(r.hits.is_empty());
        assert_eq!(r.scanned, 0);
        assert!(r.error.is_none(), "目录不存在不是「查询错误」");
    }

    /// 真的落一次盘：建目录、写两个 md 和一个 txt，
    /// 验证「搜到了该搜的、跳过了不该搜的」。
    #[test]
    fn search_dir_finds_markdown_and_skips_other_files() {
        let dir = std::env::temp_dir().join(format!(
            "antheia-projsearch-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("one.md"), "hello world\n").unwrap();
        std::fs::write(dir.join("two.md"), "nothing here\nhello again\n").unwrap();
        std::fs::write(dir.join("skip.txt"), "hello in txt\n").unwrap();

        let r = search_dir(&dir, "hello", opts());
        let names: Vec<String> = r
            .hits
            .iter()
            .map(|h| h.path.file_name().unwrap().to_string_lossy().to_string())
            .collect();
        assert_eq!(r.hits.len(), 2, "应当正好两条：{names:?}");
        assert_eq!(r.scanned, 2, "只应当扫两个 md");
        assert!(
            !names.contains(&"skip.txt".to_string()),
            "txt 不该被搜：{names:?}"
        );
        assert!(!r.truncated);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
