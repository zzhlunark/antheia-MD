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

