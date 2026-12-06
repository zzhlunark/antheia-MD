//! 设置项的**声明式清单**：设置页的导航、卡片、搜索、键盘操作都只读这一份。
//!
//! 每一项只描述「它是什么、怎么读、怎么写」；写入一律走 `Editor` 上已有的
//! 方法或字段 + `session::save`，与命令面板、快捷键、标题栏是同一条路径 ——
//! 这里不存在第二份逻辑，也不放没有接线的开关。
//!
//! 「快捷键」分类由 `command_palette::COMMANDS` 的键位提示派生，再补上
//! 不进命令面板的几个全局键；键位的唯一来源仍是 `handle_key` / `table_menu`。

use std::sync::LazyLock;

use gpui::{Context, Window};

use super::catalog::{ABOUT, EXTRA_KEYS, SETTINGS, shortcut_group};
use crate::command_palette::COMMANDS;
use crate::editor::Editor;

/// 左侧导航的分类。声明顺序 = 导航顺序 = 搜索结果的分组顺序。
///
/// 没有「表格」：表格没有可调的偏好，它的键位归在「快捷键」里。
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Category {
    General,
    Editor,
    Appearance,
    Files,
    Shortcuts,
    About,
}

impl Category {
    pub const ALL: [Category; 6] = [
        Category::General,
        Category::Editor,
        Category::Appearance,
        Category::Files,
        Category::Shortcuts,
        Category::About,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Category::General => "通用",
            Category::Editor => "编辑器",
            Category::Appearance => "外观",
            Category::Files => "文件与保存",
            Category::Shortcuts => "快捷键",
            Category::About => "关于",
        }
    }

    /// Lucide 图标名（`assets/icons/<name>.svg`）。
    pub fn icon(self) -> &'static str {
        match self {
            Category::General => "settings",
            Category::Editor => "pencil",
            Category::Appearance => "brush",
            Category::Files => "file",
            Category::Shortcuts => "keyboard",
            Category::About => "info",
        }
    }
}

pub(super) type Win<'a> = &'a mut Window;
pub(super) type Cx<'a, 'b> = &'a mut Context<'b, Editor>;

/// 一行右侧的控件，连同读写它的函数。
#[derive(Clone, Copy)]
pub enum Control {
    /// 开关。
    Toggle {
        get: fn(&Editor) -> bool,
        set: fn(&mut Editor, bool, Win, Cx),
    },
    /// 几选一（分段控件）。`get` 为 `None` = 配置里是手写的值，哪个都不是。
    Choice {
        options: &'static [&'static str],
        get: fn(&Editor) -> Option<usize>,
        set: fn(&mut Editor, usize, Win, Cx),
    },
    /// 数值步进（− 值 +）。
    Stepper {
        min: f32,
        max: f32,
        step: f32,
        unit: &'static str,
        get: fn(&Editor) -> f32,
        set: fn(&mut Editor, f32, Win, Cx),
    },
    /// 字体：下拉样式的按钮，打开字体选择器。
    Font,
    /// 一个动作按钮。
    Action {
        label: &'static str,
        run: fn(&mut Editor, Win, Cx),
    },
    /// 只读的值（版本号）。
    Info(fn(&Editor) -> String),
    /// 只读的键位。
    Keys(&'static str),
}

#[derive(Clone, Copy)]
pub struct Setting {
    /// 稳定的标识（测试、元素 id 用）。快捷键项用标题，与设置项不重名。
    pub id: &'static str,
    pub category: Category,
    /// 分类内的卡片分组标题。
    pub group: &'static str,
    pub title: &'static str,
    /// 一句灰色短提示（≤ 12 字），只在补充了信息时写；空 = 不显示。
    pub hint: &'static str,
    /// 只参与搜索、不显示：英文别名、拼音。
    pub keywords: &'static str,
    pub control: Control,
}

const SHORTCUT_GROUPS: [&str; 4] = ["常用", "编辑", "视图", "表格"];

fn build() -> Vec<Setting> {
    let mut out: Vec<Setting> = SETTINGS.to_vec();
    let mut keys: Vec<(&'static str, &'static str, &'static str)> = COMMANDS
        .iter()
        .filter(|c| !c.hint.is_empty())
        .map(|c| (c.title, c.hint, shortcut_group(c.kind)))
        .chain(EXTRA_KEYS.iter().copied())
        .collect();
    keys.sort_by_key(|&(_, _, g)| SHORTCUT_GROUPS.iter().position(|x| *x == g));
    out.extend(keys.into_iter().map(|(title, keys, group)| Setting {
        id: title,
        category: Category::Shortcuts,
        group,
        title,
        hint: "",
        keywords: "shortcut key kuaijiejian jianwei",
        control: Control::Keys(keys),
    }));
    out.extend_from_slice(ABOUT);
    // 稳定排序：分类按导航顺序，分类内保持声明顺序。
    out.sort_by_key(|s| s.category);
    out
}

/// 全部设置项（按分类排好）。
pub fn all() -> &'static [Setting] {
    static ALL: LazyLock<Vec<Setting>> = LazyLock::new(build);
    &ALL
}

/// 某个分类下的项（全表下标）。
pub fn in_category(c: Category) -> Vec<usize> {
    all()
        .iter()
        .enumerate()
        .filter(|(_, s)| s.category == c)
        .map(|(i, _)| i)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 清单自洽：id 唯一、每个分类都有内容、提示不超过 12 个汉字宽、
    /// 分段控件至少两档。
    #[test]
    fn registry_is_consistent() {
        let all = all();
        let mut ids: Vec<&str> = all.iter().map(|s| s.id).collect();
        ids.sort();
        let n = ids.len();
        ids.dedup();
        assert_eq!(ids.len(), n, "设置项 id 必须唯一");
        for c in Category::ALL {
            assert!(
                !in_category(c).is_empty(),
                "分类「{}」不能是空的",
                c.label()
            );
        }
        for s in all {
            // 按汉字宽度计：ASCII 算半个字。
            let width: f32 = s.hint.chars().map(|c| if c.is_ascii() { 0.5 } else { 1.0 }).sum();
            assert!(width <= 12.0, "提示太长：{}", s.hint);
            if let Control::Choice { options, .. } = s.control {
                assert!(options.len() >= 2, "{} 至少两档", s.id);
            }
        }
        // 分类按导航顺序排好，同组相邻（卡片按组切分）。
        assert!(all.windows(2).all(|w| w[0].category <= w[1].category));
        for c in Category::ALL {
            let groups: Vec<&str> = in_category(c).iter().map(|&i| all[i].group).collect();
            let mut seen: Vec<&str> = Vec::new();
            for (i, g) in groups.iter().enumerate() {
                if i == 0 || groups[i - 1] != *g {
                    assert!(!seen.contains(g), "「{g}」组被拆成了两段");
                    seen.push(g);
                }
            }
        }
    }
}
