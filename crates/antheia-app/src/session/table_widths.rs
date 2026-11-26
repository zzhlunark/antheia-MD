//! 表格列宽的按文件持久化（读 / 写 / 随重命名迁移）。

use super::*;

/// 表格列宽存档（BACKLOG F-05）。
///
/// 按文档路径归档，每条是「表格块指纹 → 各列宽度」。`BlockId` 是内容
/// 寻址的（见 `antheia_layout`），文件没改的表格重开后指纹不变，列宽
/// 因此能跟着文件走。**只**存 id 与宽度：主题 / 字号 / 视图模式这些
/// 会话内会变的量不进档 —— 回填发生在绘制侧的缓存 miss 上，见
/// `doc_view::layout_table_cells`。
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TableWidthEntry {
    /// `BlockId` 的两个 u64。
    pub id: [u64; 2],
    pub widths: Vec<f32>,
}

pub(crate) fn table_widths_path() -> PathBuf {
    data_dir().join("table-widths.json")
}

pub fn rename_table_widths(old_keys: &[String], new_key: &str) {
    let path = table_widths_path();
    let Ok(bytes) = fs::read(&path) else { return };
    let Ok(mut entries) = serde_json::from_slice::<std::collections::BTreeMap<String, Vec<TableWidthEntry>>>(&bytes) else { return };
    let mut renamed = None;
    for key in old_keys.iter().filter(|key| key.as_str() != new_key) {
        if let Some(widths) = entries.remove(key) {
            renamed.get_or_insert(widths);
        }
    }
    if let Some(widths) = renamed {
        entries.insert(new_key.to_owned(), widths);
        if let Ok(bytes) = serde_json::to_vec(&entries) {
            let _ = atomic_write(&path, &bytes);
        }
    }
}

/// 读某份文档存过的列宽。
pub fn load_table_widths(path: &str) -> Vec<TableWidthEntry> {
    let Ok(bytes) = fs::read(table_widths_path()) else {
        return Vec::new();
    };
    let Ok(file) = serde_json::from_slice::<
        std::collections::BTreeMap<String, Vec<TableWidthEntry>>,
    >(&bytes)
    else {
        return Vec::new();
    };
    file.get(path).cloned().unwrap_or_default()
}

/// 把某份文档的列宽写回存档（该路径的条目整份替换）。
///
/// 上限 200 份文档：超了之后不再新增路径，但**不删旧数据** —— 这里
/// 没有可靠的「最久没用」信息，挑着删可能刚好删掉用户在意的那个。
pub fn save_table_widths(path: &str, entries: Vec<TableWidthEntry>) {
    if entries.is_empty() {
        return;
    }
    let mut file: std::collections::BTreeMap<String, Vec<TableWidthEntry>> =
        fs::read(table_widths_path())
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
    if !file.contains_key(path) && file.len() >= 200 {
        return;
    }
    file.insert(path.to_string(), entries);
    if let Ok(bytes) = serde_json::to_vec(&file) {
        let _ = atomic_write(&table_widths_path(), &bytes);
    }
}
