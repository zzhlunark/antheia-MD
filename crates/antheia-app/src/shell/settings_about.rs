//! 设置里的「关于」页，和「外观」页的字体选择（本机字体的下拉框，可以打字搜索）。

use cpui::Ui;

use super::Workbench;
use super::look::rgb;

const REPO: &str = "https://github.com/zzhlunark/antheia-MD";
const LICENSE: &str = "https://github.com/zzhlunark/antheia-MD/blob/HEAD/LICENSE";
const NOTICE: &str = "https://github.com/zzhlunark/antheia-MD/blob/HEAD/NOTICE";

/// 读取程序旁的第三方声明，macOS 应用包也查 Contents/Resources。
fn notices_file(dir: &std::path::Path) -> Option<std::path::PathBuf> {
    let find = |directory: &std::path::Path| {
        ["THIRD-PARTY-NOTICES.html", "NOTICE"].iter().map(|n| directory.join(n)).find(|p| p.is_file())
    };
    let beside = find(dir);
    #[cfg(target_os = "macos")]
    return beside.or_else(|| find(&dir.parent()?.join("Resources")));
    #[cfg(not(target_os = "macos"))]
    beside
}

/// 字体选哪一种：界面、正文、代码。
#[derive(Clone, Copy)]
pub(super) enum Face {
    Ui,
    Prose,
    Mono,
}

impl Workbench {
    pub(super) fn about_page(&mut self, ui: &mut Ui<'_>) -> bool {
        let t = self.theme.clone();
        let mut check = false;
        ui.column().w_fill().items_center().gap(6).pt(18).pb(14).children(|ui| {
            let c = t.text;
            let h = 52.0;
            let px = (h * ui.scale_factor()).round() as u32;
            if let Some(mark) = crate::icons::wordmark([c.r, c.g, c.b], px) {
                ui.image(&mark).size(h * crate::icons::wordmark_aspect(), h);
            }
            ui.text(format_args!("版本 {}", crate::update::CURRENT_VERSION)).text_size(12.5).text_color(rgb(t.text_muted));
            ui.text("轻巧的 Markdown 编辑器，写什么看什么").text_size(12).text_color(rgb(t.text_faint));
        });
        ui.row().w_fill().h(1).bg(rgb(t.border)).children(|_| {});
        let link = |ui: &mut Ui<'_>, name: &str, value: &str, url: &'static str| {
            super::settings::row(ui, &t, name, value, |ui| {
                if ui.button("打开").outline().small().clicked() {
                    crate::platform::open_url(url);
                }
            });
        };
        link(ui, "代码仓库", "github.com/zzhlunark/antheia-MD", REPO);
        link(ui, "许可证", "Apache-2.0", LICENSE);
        super::settings::row(ui, &t, "第三方声明", "用到的开源代码与字形", |ui| {
            if ui.button("打开").outline().small().clicked() {
                let exe_dir = std::env::current_exe().ok().and_then(|p| p.parent().map(std::path::Path::to_path_buf));
                match exe_dir.and_then(|d| notices_file(&d)) {
                    Some(file) => crate::platform::open_url(&file.to_string_lossy()),
                    None => crate::platform::open_url(NOTICE),
                }
            }
        });
        super::settings::row(ui, &t, "检查更新", "从 GitHub 查最新的版本", |ui| {
            check = ui.button("立即检查").outline().small().clicked();
        });
        check
    }

    /// 选字体的一行；返回是否换了。
    pub(super) fn font_row(&mut self, ui: &mut Ui<'_>, face: Face) -> bool {
        let t = self.theme.clone();
        let (name, hint) = match face {
            Face::Ui => ("界面字体", "菜单、按钮、侧栏"),
            Face::Prose => ("正文字体", "缺的字由系统字体补上"),
            Face::Mono => ("代码字体", "只列等宽字体"),
        };
        let slot = match face {
            Face::Ui => &mut self.settings.ui_font,
            Face::Prose => &mut self.settings.font_family,
            Face::Mono => &mut self.settings.mono_font,
        };
        let before = slot.clone();
        super::settings::row(ui, &t, name, hint, |ui| {
            let Some((all, mono)) = crate::theme_bridge::installed() else {
                ui.text("正在读取本机字体…").text_size(12).text_color(rgb(t.text_faint));
                ui.request_repaint();
                return;
            };
            let names = if matches!(face, Face::Mono) { mono } else { all };
            let options = options(names);
            ui.key(("font", name), |ui| {
                ui.combobox(slot, &options).placeholder("默认").w(220);
            });
        });
        *slot != before
    }
}

/// 下拉框的选项：第一项「默认」（空串），其后是字体名；同一份字体表只做一次。
fn options(names: &'static [String]) -> &'static [(String, String)] {
    use std::sync::OnceLock;
    static ALL: OnceLock<Vec<(String, String)>> = OnceLock::new();
    static MONO: OnceLock<Vec<(String, String)>> = OnceLock::new();
    let cell = if crate::theme_bridge::installed().is_some_and(|(all, _)| std::ptr::eq(all.as_slice(), names)) {
        &ALL
    } else {
        &MONO
    };
    cell.get_or_init(|| {
        std::iter::once((String::new(), "默认".to_string())).chain(names.iter().map(|n| (n.clone(), n.clone()))).collect()
    })
}

#[cfg(test)]
mod tests {
    use super::notices_file;

    #[test]
    fn notices_prefer_generated_file_then_notice() {
        let dir = std::env::temp_dir().join(format!("antheia-notices-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(notices_file(&dir), None);
        std::fs::write(dir.join("NOTICE"), "n").unwrap();
        assert_eq!(notices_file(&dir), Some(dir.join("NOTICE")));
        std::fs::write(dir.join("THIRD-PARTY-NOTICES.html"), "t").unwrap();
        assert_eq!(notices_file(&dir), Some(dir.join("THIRD-PARTY-NOTICES.html")));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn notices_are_found_in_app_resources() {
        let dir = std::env::temp_dir().join(format!("antheia-notices-app-{}", std::process::id()));
        let macos = dir.join("Antheia-MD.app/Contents/MacOS");
        let resources = dir.join("Antheia-MD.app/Contents/Resources");
        std::fs::create_dir_all(&macos).unwrap();
        std::fs::create_dir_all(&resources).unwrap();
        let notice = resources.join("THIRD-PARTY-NOTICES.html");
        std::fs::write(&notice, "t").unwrap();
        assert_eq!(notices_file(&macos), Some(notice));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
