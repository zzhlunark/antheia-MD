//! 本机 Markdown 文件的索引，给「查找文件」用：在后台扫一遍常用位置（桌面、文档、下载、
//! OneDrive、打开过的文件夹），只存路径。搜索支持子序列模糊匹配和中文的拼音首字母。
//!
//! 索引过期（默认一分钟）后再次搜索会在后台重扫，扫的过程中仍用旧结果，界面不等。

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use crate::files::{is_markdown_path, should_skip_dir};

/// 一次扫描最多收多少个文件、最多看多少个目录项，防止扫到整块硬盘。
const MAX_FILES: usize = 50_000;
const MAX_VISITS: usize = 400_000;
const MAX_DEPTH: usize = 12;
const STALE: Duration = Duration::from_secs(60);

#[derive(Default)]
struct State {
    paths: Vec<Box<str>>,
    built: Option<Instant>,
    roots: Vec<PathBuf>,
}

fn state() -> &'static Mutex<State> {
    static S: OnceLock<Mutex<State>> = OnceLock::new();
    S.get_or_init(Default::default)
}

static BUILDING: AtomicBool = AtomicBool::new(false);

/// 常用位置：用户目录下的桌面、文档、下载和各个 OneDrive。
pub fn default_roots() -> Vec<PathBuf> {
    let Some(home) = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")).map(PathBuf::from) else {
        return Vec::new();
    };
    let mut roots: Vec<PathBuf> = ["Desktop", "Documents", "Downloads", "桌面", "文档", "下载"].iter().map(|d| home.join(d)).collect();
    if let Ok(rd) = std::fs::read_dir(&home) {
        roots.extend(rd.flatten().map(|e| e.path()).filter(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with("OneDrive"))));
    }
    roots.retain(|p| p.is_dir());
    roots
}

/// 加入要扫的位置（打开过的文件所在的文件夹）。新位置会让索引在下次搜索时重建。
pub fn add_root(dir: &Path) {
    let mut s = state().lock().unwrap_or_else(|e| e.into_inner());
    if !s.roots.iter().any(|r| dir.starts_with(r)) {
        s.roots.retain(|r| !r.starts_with(dir));
        s.roots.push(dir.to_path_buf());
        s.built = None;
    }
}

/// 索引过期或没建时在后台重建。
pub fn refresh() {
    let stale = {
        let s = state().lock().unwrap_or_else(|e| e.into_inner());
        s.built.is_none_or(|t| t.elapsed() > STALE)
    };
    if !stale || BUILDING.swap(true, Ordering::AcqRel) {
        return;
    }
    std::thread::Builder::new()
        .name("antheia-index".into())
        .spawn(|| {
            let roots = {
                let s = state().lock().unwrap_or_else(|e| e.into_inner());
                let mut r = default_roots();
                for extra in &s.roots {
                    if !r.iter().any(|x| extra.starts_with(x)) {
                        r.push(extra.clone());
                    }
                }
                r
            };
            let paths = scan(&roots);
            let mut s = state().lock().unwrap_or_else(|e| e.into_inner());
            s.paths = paths;
            s.built = Some(Instant::now());
            BUILDING.store(false, Ordering::Release);
        })
        .map_or_else(|_| BUILDING.store(false, Ordering::Release), |_| ());
}

/// 扫描 `roots` 下的 Markdown 文件。
pub fn scan(roots: &[PathBuf]) -> Vec<Box<str>> {
    let mut out = Vec::new();
    let mut visits = 0;
    let mut stack: Vec<(PathBuf, usize)> = roots.iter().map(|r| (r.clone(), 0)).collect();
    while let Some((dir, depth)) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&dir) else { continue };
        for entry in rd.flatten() {
            visits += 1;
            if visits > MAX_VISITS || out.len() >= MAX_FILES {
                return finish(out);
            }
            let Ok(ty) = entry.file_type() else { continue };
            let path = entry.path();
            if ty.is_dir() {
                let name = entry.file_name();
                let skip = name.to_str().is_none_or(|n| should_skip_dir(n) || n.eq_ignore_ascii_case("AppData") || n.starts_with('$'));
                if !skip && depth < MAX_DEPTH {
                    stack.push((path, depth + 1));
                }
            } else if is_markdown_path(&path)
                && let Some(s) = path.to_str()
            {
                out.push(Box::from(s));
            }
        }
    }
    finish(out)
}

fn finish(mut out: Vec<Box<str>>) -> Vec<Box<str>> {
    out.sort_unstable();
    out.dedup();
    out.shrink_to_fit();
    out
}

/// 索引里的全部文件（按路径排序）。
pub fn snapshot() -> Vec<PathBuf> {
    refresh();
    let s = state().lock().unwrap_or_else(|e| e.into_inner());
    s.paths.iter().map(|p| PathBuf::from(&**p)).collect()
}

/// 按 `query` 搜索索引，最好的在前，最多 `limit` 条。
pub fn search(query: &str, limit: usize) -> Vec<PathBuf> {
    refresh();
    let s = state().lock().unwrap_or_else(|e| e.into_inner());
    rank(s.paths.iter().map(|p| &**p), query, limit)
}

/// 对一组路径打分排序（单独拿出来，方便测试）。
pub fn rank<'a>(paths: impl Iterator<Item = &'a str>, query: &str, limit: usize) -> Vec<PathBuf> {
    let q: Vec<char> = query.trim().to_lowercase().chars().filter(|c| !c.is_whitespace()).collect();
    if q.is_empty() {
        return Vec::new();
    }
    let mut hits: Vec<(i32, &str)> = paths.filter_map(|p| score(p, &q).map(|s| (s, p))).collect();
    hits.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.len().cmp(&b.1.len())));
    hits.into_iter().take(limit).map(|(_, p)| PathBuf::from(p)).collect()
}

/// 一个路径对查询 `q`（已小写、去空白）的得分；不匹配为 `None`。
/// 文件名命中远高于目录命中；连续命中、从词首开始的命中加分；拼音首字母也算。
fn score(path: &str, q: &[char]) -> Option<i32> {
    let name = path.rsplit(['/', '\\']).next().unwrap_or(path);
    let stem = name.rsplit_once('.').map_or(name, |(s, _)| s);
    let lower: String = stem.to_lowercase();
    let qs: String = q.iter().collect();
    if lower == qs {
        return Some(1000);
    }
    if let Some(i) = lower.find(&qs) {
        return Some(800 - i.min(100) as i32);
    }
    let initials = initials(stem);
    if let Some(i) = initials.find(&qs) {
        return Some(700 - i.min(100) as i32);
    }
    if let Some(s) = subsequence(&lower, q) {
        return Some(400 + s);
    }
    // 目录也算，但分低：输入「项目 笔记」能找到「项目/笔记.md」。
    let full = path.to_lowercase();
    subsequence(&full, q).map(|s| 100 + s / 2)
}

/// 子序列匹配：`q` 的字依次出现在 `text` 里。连续越多分越高。
fn subsequence(text: &str, q: &[char]) -> Option<i32> {
    let mut it = text.chars();
    let (mut score, mut run) = (0, 0);
    for &c in q {
        let mut gap = 0;
        loop {
            let t = it.next()?;
            if t == c {
                break;
            }
            gap += 1;
        }
        run = if gap == 0 { run + 1 } else { 0 };
        score += 2 + run * 3 - gap.min(5);
    }
    Some(score)
}

/// 每个字的首字母：英文、数字原样，汉字取拼音首字母（「项目笔记」→ `xmbj`）。
pub fn initials(text: &str) -> String {
    use pinyin::ToPinyin;
    text.chars()
        .filter_map(|c| match c.to_pinyin() {
            Some(p) => p.first_letter().chars().next(),
            None if c.is_alphanumeric() => c.to_lowercase().next(),
            None => None,
        })
        .collect()
}
