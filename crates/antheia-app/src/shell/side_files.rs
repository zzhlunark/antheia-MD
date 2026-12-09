//! 侧栏「文件」页：顶部就地筛选；不筛选时依次是此文件夹、最近、各位置的全部文件（按文件夹分组、可折叠）。
//! 三组各自独立：最近是单独维护的列表，可以和下面重复；打开一个文件，下面的列表不挪位置。
//! 输入后在整个文件索引里模糊匹配（拼音首字母也行）。

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use cpui::Ui;

use super::look::{hover, icon, rgb, selected_bg};
use super::Workbench;

/// 侧栏缓存的索引快照多久刷新一次。
const SNAPSHOT_TTL: Duration = Duration::from_secs(4);
/// 不筛选时最多列多少个文件（再多就靠筛选）。
const LIST_LIMIT: usize = 600;

/// 文件页的状态：筛选词与索引快照。
#[derive(Default)]
pub(crate) struct SideFiles {
    pub(crate) query: String,
    snapshot: Vec<PathBuf>,
    taken: Option<Instant>,
    ranked_query: Option<String>,
    ranked_here: Vec<PathBuf>,
    ranked_recent: Vec<PathBuf>,
    ranked: Vec<PathBuf>,
    /// 折叠起来的文件夹。
    folded: Vec<PathBuf>,
}

impl SideFiles {
    fn paths(&mut self) -> &[PathBuf] {
        if self.taken.is_none_or(|t| t.elapsed() > SNAPSHOT_TTL) {
            self.snapshot = antheia_io::index::snapshot();
            self.taken = Some(Instant::now());
            self.ranked_query = None;
        }
        &self.snapshot
    }

    fn rank(&mut self, query: &str, recent: &[PathBuf], here: &[PathBuf]) -> Vec<PathBuf> {
        self.paths();
        if self.ranked_query.as_deref() != Some(query)
            || self.ranked_here != here
            || self.ranked_recent != recent
        {
            let mut paths: Vec<&str> = self
                .snapshot
                .iter()
                .chain(recent)
                .chain(here)
                .filter_map(|path| path.to_str())
                .collect();
            paths.sort_unstable();
            paths.dedup();
            self.ranked = antheia_io::index::rank(paths.into_iter(), query, 80);
            self.ranked_query = Some(query.to_owned());
            self.ranked_here = here.to_vec();
            self.ranked_recent = recent.to_vec();
        }
        self.ranked.clone()
    }
}

enum Act {
    Open(PathBuf),
    Menu(PathBuf, (f32, f32)),
    Fold(PathBuf),
}

impl Workbench {
    pub(crate) fn file_list(&mut self, ui: &mut Ui<'_>) {
        let t = self.theme.clone();
        let current = self.editor().path.clone();
        let mut act = None;
        // 筛选框：放大镜 + 输入，带清除。
        ui.row().w_fill().px(8).pb(6).children(|ui| {
            ui.text_input(&mut self.side_files.query).placeholder("筛选文件 · 拼音首字母也行").icon(icon("search")).clearable().small().w_fill();
        });
        let q = self.side_files.query.trim().to_string();
        let here: Vec<PathBuf> = current.as_ref().and_then(|p| p.parent()).map(antheia_io::list_markdown_files).unwrap_or_default();
        let recent: Vec<PathBuf> = self.settings.recent.iter().map(|r| PathBuf::from(&r.path)).filter(|p| p.exists()).take(8).collect();
        let all: Vec<PathBuf> = if q.is_empty() {
            self.side_files
                .paths()
                .iter()
                .take(LIST_LIMIT)
                .cloned()
                .collect()
        } else {
            Vec::new()
        };
        let hits = if q.is_empty() {
            Vec::new()
        } else {
            self.side_files.rank(&q, &recent, &here)
        };
        let folded = self.side_files.folded.clone();
        ui.scroll().w_fill().h_fill().px(8).pb(12).children(|ui| {
            if !q.is_empty() {
                if hits.is_empty() {
                    note(ui, &t, "没有匹配的文件");
                }
                for p in &hits {
                    file_row(ui, &t, "hit", p, current.as_deref(), true, &mut act);
                }
                return;
            }
            if !here.is_empty() {
                section(ui, &t, "此文件夹", true);
                for p in &here {
                    self.file_or_rename(ui, p, current.as_deref(), false, &mut act);
                }
            }
            if !recent.is_empty() {
                section(ui, &t, "最近", here.is_empty());
                for p in &recent {
                    file_row(ui, &t, "recent", p, current.as_deref(), true, &mut act);
                }
            }
            // 其余按文件夹分组。
            let mut groups: BTreeMap<&Path, Vec<&PathBuf>> = BTreeMap::new();
            for p in &all {
                if let Some(dir) = p.parent() {
                    groups.entry(dir).or_default().push(p);
                }
            }
            if !groups.is_empty() {
                section(ui, &t, "全部", here.is_empty() && recent.is_empty());
            } else if here.is_empty() {
                note(ui, &t, "正在建立文件索引…");
            }
            for (dir, files) in groups {
                let open = !folded.iter().any(|f| f == dir);
                folder_row(ui, &t, dir, files.len(), open, &mut act);
                if open {
                    for p in files {
                        ui.row().w_fill().pl(14).children(|ui| file_row(ui, &t, "all", p, current.as_deref(), false, &mut act));
                    }
                }
            }
        });
        match act {
            Some(Act::Open(p)) => self.open_path(p),
            Some(Act::Menu(p, at)) => self.open_file_menu(p, at),
            Some(Act::Fold(dir)) => {
                let f = &mut self.side_files.folded;
                match f.iter().position(|d| *d == dir) {
                    Some(i) => {
                        f.remove(i);
                    }
                    None => f.push(dir),
                }
            }
            None => {}
        }
    }

    /// 此文件夹里的一项；正在重命名时是输入框。
    fn file_or_rename(&mut self, ui: &mut Ui<'_>, p: &Path, current: Option<&Path>, show_dir: bool, act: &mut Option<Act>) {
        if let Some(r) = self.renaming.as_mut().filter(|r| r.path == p) {
            ui.key(("rename", p.to_string_lossy().as_ref()), |ui| {
                ui.row().w_fill().px(4).py(1).children(|ui| {
                    ui.text_input(&mut r.name).autofocus();
                });
            });
            return;
        }
        let t = self.theme.clone();
        file_row(ui, &t, "here", p, current, show_dir, act);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cached_rank_matches_sorted_deduplicated_pool() {
        let mut files = SideFiles {
            snapshot: (0..100)
                .rev()
                .map(|i| PathBuf::from(format!("C:/notes/笔记-{i:03}.md")))
                .collect(),
            taken: Some(Instant::now()),
            ..Default::default()
        };
        let recent = vec![files.snapshot[3].clone(), PathBuf::from("C:/recent/笔记.md")];
        let here = vec![recent[0].clone(), PathBuf::from("C:/here/笔记.md")];
        let mut pool: Vec<&str> = files
            .snapshot
            .iter()
            .chain(&recent)
            .chain(&here)
            .filter_map(|p| p.to_str())
            .collect();
        pool.sort_unstable();
        pool.dedup();
        let expected = antheia_io::index::rank(pool.into_iter(), "bj", 80);

        let hits = files.rank("bj", &recent, &here);
        assert_eq!(hits, expected);
        assert_eq!(hits.len(), 80);
        assert_eq!(
            hits.iter()
                .collect::<std::collections::BTreeSet<_>>()
                .len(),
            hits.len()
        );
        assert_eq!(files.rank("bj", &recent, &here), expected);
    }

    #[test]
    fn rank_cache_tracks_query_here_and_recent_changes() {
        let mut files = SideFiles {
            taken: Some(Instant::now()),
            ..Default::default()
        };
        let mut recent = vec![PathBuf::from("C:/recent/beta.md")];
        let mut here = vec![PathBuf::from("C:/here/alpha.md")];
        assert_eq!(files.rank("alpha", &recent, &here), here);
        assert_eq!(files.rank("beta", &recent, &here), recent);

        recent[0] = PathBuf::from("C:/recent/beta-new.md");
        assert_eq!(files.rank("beta", &recent, &here), recent);

        recent.clear();
        assert!(files.rank("beta", &recent, &here).is_empty());
        here[0] = PathBuf::from("C:/here/beta.md");
        assert_eq!(files.rank("beta", &recent, &here), here);
    }

    #[test]
    fn snapshot_refresh_invalidates_rank_cache() {
        let mut files = SideFiles {
            taken: Some(Instant::now() - SNAPSHOT_TTL - Duration::from_secs(1)),
            ranked_query: Some("snapshot-refresh".into()),
            ranked: vec![PathBuf::from("cached-result.md")],
            ..Default::default()
        };
        files.paths();
        assert!(files.ranked_query.is_none());

        let expected = antheia_io::index::rank(
            files.snapshot.iter().filter_map(|p| p.to_str()),
            "snapshot-refresh",
            80,
        );
        assert_eq!(files.rank("snapshot-refresh", &[], &[]), expected);
        assert_eq!(files.ranked_query.as_deref(), Some("snapshot-refresh"));
    }
}

/// 分组标题；不是第一组时上面一条淡淡的分隔线。
fn section(ui: &mut Ui<'_>, t: &antheia_theme::Theme, label: &str, first: bool) {
    if !first {
        ui.row().w_fill().px(8).pt(12).children(|ui| {
            ui.row().w_fill().h(1).bg(rgb(t.border)).children(|_| {});
        });
    }
    ui.row().w_fill().px(8).pt(if first { 6 } else { 10 }).pb(5).children(|ui| {
        ui.text(label).text_size(12).text_color(rgb(t.text_muted)).font_medium();
    });
}

fn note(ui: &mut Ui<'_>, t: &antheia_theme::Theme, text: &str) {
    ui.row().p(8).children(|ui| {
        ui.text(text).text_size(13).text_color(rgb(t.text_faint));
    });
}

/// 文件夹标题：折叠箭头 + 文件夹名 + 数量；悬停显示完整路径。
fn folder_row(ui: &mut Ui<'_>, t: &antheia_theme::Theme, dir: &Path, count: usize, open: bool, act: &mut Option<Act>) {
    let name = dir.file_name().map_or_else(|| antheia_io::display_path(dir), |n| n.to_string_lossy().into_owned());
    let hv = hover(t);
    ui.key(("dir", dir.to_string_lossy().as_ref()), |ui| {
        let (_, r) = ui.row().w_fill().px(6).py(4).gap(5).items_center().rounded(5).hover(move |s| s.bg(hv)).children_with_response(|ui| {
            ui.glyph(icon(if open { "chevron-down" } else { "chevron-right" }), 12.0, rgb(t.text_faint));
            ui.glyph(icon("folder"), 13.0, rgb(t.text_muted));
            ui.row().w_fill().min_w(0).children(|ui| {
                ui.text(&name).text_size(12.5).text_color(rgb(t.text_muted)).truncate();
            });
            ui.text(count.to_string()).text_size(11).text_color(rgb(t.text_faint));
        });
        super::tip::tip(&r, &antheia_io::display_path(dir));
        if r.clicked() {
            *act = Some(Act::Fold(dir.to_path_buf()));
        }
    });
}

/// 一个文件；`show_dir` 时在名字后面淡淡标上所在文件夹。同一个文件可能同时在几组里出现，
/// `group` 把它们分开，不然悬停、提示会认错行。
fn file_row(ui: &mut Ui<'_>, t: &antheia_theme::Theme, group: &str, p: &Path, current: Option<&Path>, show_dir: bool, act: &mut Option<Act>) {
    let on = current == Some(p);
    let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let dir = p.parent().and_then(|d| d.file_name()).map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let (hv, sel) = (hover(t), selected_bg(t));
    ui.key(("file", group, p.to_string_lossy().as_ref()), |ui| {
        let (_, r) = ui
            .row()
            .w_fill()
            .px(8)
            .py(4)
            .gap(6)
            .items_center()
            .rounded(5)
            .when(on, |c| c.bg(sel))
            .hover(move |s| if on { s } else { s.bg(hv) })
            .children_with_response(|ui| {
                ui.row().w_fill().min_w(0).children(|ui| {
                    ui.text(&name).text_size(13).text_color(if on { rgb(t.accent) } else { rgb(t.text) }).truncate();
                });
                if show_dir && !dir.is_empty() {
                    ui.row().max_w(90).children(|ui| {
                        ui.text(&dir).text_size(11).text_color(rgb(t.text_faint)).truncate();
                    });
                }
            });
        super::tip::tip(&r, &antheia_io::display_path(p));
        if r.clicked() {
            *act = Some(Act::Open(p.to_path_buf()));
        }
        if r.secondary_clicked() {
            *act = Some(Act::Menu(p.to_path_buf(), ui.pointer().unwrap_or((0.0, 0.0))));
        }
    });
}
