//! 会话数据的单元测试：恢复槽位文件名、显示文件名、表格列宽往返。

use super::*;

#[cfg(test)]
mod slot_tests {
    use super::slot_of_file_name;

    #[test]
    fn recovery_file_names_map_back_to_their_slot() {
        assert_eq!(slot_of_file_name("recovery-0.json"), Some(0));
        assert_eq!(slot_of_file_name("recovery-7.json"), Some(7));
    }

    /// 不相关的文件不能被当成恢复快照。
    #[test]
    fn unrelated_files_are_not_recovery_snapshots() {
        for name in ["settings.json", "recovery.json", "recovery-.json", "recovery-x.json", "recovery-1.tmp"] {
            assert_eq!(slot_of_file_name(name), None, "{name}");
        }
    }
}

#[cfg(test)]
mod file_name_tests {
    use super::display_file_name;
    use std::path::Path;

    #[test]
    fn markdown_extensions_are_hidden_only_when_requested() {
        assert!(!crate::session::Settings::default().show_file_extensions);
        assert_eq!(display_file_name(Path::new("notes/蛇我其谁.MD"), false), "蛇我其谁");
        assert_eq!(display_file_name(Path::new("notes/蛇我其谁.MD"), true), "蛇我其谁.MD");
        assert_eq!(display_file_name(Path::new("notes/image.png"), false), "image.png");
    }
}

#[cfg(test)]
mod table_width_tests {
    use super::*;

    /// 存进去再读出来要一模一样，且**别的路径读不到** ——
    /// 列宽是跟着文件走的，串了就是 A 文档的表格套上 B 文档的宽度。
    #[test]
    fn table_widths_roundtrip_per_path() {
        let entries = vec![TableWidthEntry {
            id: [11, 22],
            widths: vec![100.5, 60.0, 240.0],
        }];
        save_table_widths("C:\\笔记\\a.md", entries);
        assert!(load_table_widths("C:\\笔记\\b.md").is_empty());

        let back = load_table_widths("C:\\笔记\\a.md");
        assert_eq!(back.len(), 1);
        assert_eq!(back[0].id, [11, 22]);
        assert_eq!(back[0].widths, vec![100.5, 60.0, 240.0]);
    }

    /// 同一路径重写是**整份替换**，不是追加 —— 旧表格没了之后，
    /// 它的旧宽度必须跟着消失，否则改版后的表会套上错误的列宽。
    #[test]
    fn saving_again_replaces_the_previous_entry() {
        save_table_widths(
            "a.md",
            vec![TableWidthEntry { id: [1, 2], widths: vec![80.0] }],
        );
        save_table_widths(
            "a.md",
            vec![TableWidthEntry { id: [3, 4], widths: vec![120.0, 90.0] }],
        );
        let back = load_table_widths("a.md");
        assert_eq!(back.len(), 1);
        assert_eq!(back[0].id, [3, 4]);
        assert_eq!(back[0].widths, vec![120.0, 90.0]);
    }

    /// 空列表不落盘：拖完列宽后表格全被删掉的文档，不该把自己
    /// 在存档里的条目抹成空（也没有任何可写的内容）。
    #[test]
    fn empty_width_lists_are_not_saved() {
        save_table_widths("never-written.md", Vec::new());
        assert!(load_table_widths("never-written.md").is_empty());
    }
}
