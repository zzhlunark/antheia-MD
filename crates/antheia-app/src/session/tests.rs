//! 会话数据的单元测试：恢复草稿标识、显示文件名、表格列宽往返。

use super::*;

#[cfg(test)]
mod slot_tests {
    use super::slot_of_file_name;

    #[test]
    fn recovery_file_names_accept_legacy_and_unique_identifiers() {
        assert_eq!(slot_of_file_name("recovery-0.json"), Some("0".into()));
        assert_eq!(slot_of_file_name("recovery-7.json"), Some("7".into()));
        assert_eq!(
            slot_of_file_name("recovery-42-1730000000000000000-3.json"),
            Some("42-1730000000000000000-3".into())
        );
    }

    #[test]
    fn new_recovery_identifiers_are_unique_and_valid() {
        let first = crate::session::next_recovery_slot();
        let second = crate::session::next_recovery_slot();

        assert_ne!(first, second);
        assert!(slot_of_file_name(&format!("recovery-{first}.json")).is_some());
        assert!(slot_of_file_name(&format!("recovery-{second}.json")).is_some());
    }

    /// 不相关的文件不能被当成恢复快照。
    #[test]
    fn unrelated_files_are_not_recovery_snapshots() {
        for name in [
            "settings.json",
            "recovery.json",
            "recovery-.json",
            "recovery-x.json",
            "recovery-1.tmp",
            "recovery-1-2.json",
            "recovery-1-2-a.json",
            "recovery-1/2/3.json",
        ] {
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
mod auto_update_setting_tests {
    use super::Settings;

    #[test]
    fn automatic_updates_are_on_for_new_and_older_settings() {
        assert!(Settings::default().auto_update);
        let old_settings = r#"{"autosave":true,"sidebar":true,"sidebar_tab":"outline","view_mode":"edit","font_size":16.0,"recent":[]}"#;
        let loaded: Settings = serde_json::from_str(old_settings).unwrap();
        assert!(loaded.auto_update);
        let disabled = old_settings.replace("\"autosave\":true", "\"autosave\":true,\"auto_update\":false");
        let loaded: Settings = serde_json::from_str(&disabled).unwrap();
        assert!(!loaded.auto_update);
    }
}

