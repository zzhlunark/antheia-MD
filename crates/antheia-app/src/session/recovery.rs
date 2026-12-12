//! 崩溃恢复草稿：按唯一标识读写 / 清理、列出可恢复草稿。

use super::*;

/// 崩溃恢复的槽位文件路径。
///
/// 必须按槽位分开。早先所有窗口共用一个
/// `recovery.json`，而后台写是互相覆盖的 —— 同时开三个未命名草稿，
/// 崩溃后只剩最后写的那一份，另外两份直接没了。恢复是丢数据的唯一
/// 后手，它自己被覆盖就等于没有。
///
/// 标识包含进程、时间戳和进程内序号，避免多个进程或窗口互相覆盖。
fn recovery_path(slot: &str) -> Option<PathBuf> {
    valid_recovery_slot(slot).then(|| data_dir().join(format!("recovery-{slot}.json")))
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Recovery {
    pub path: Option<String>,
    pub text: String,
    pub cursor: usize,
    pub saved_at: u64,
}

pub fn write_recovery(slot: &str, recovery: &Recovery) -> std::io::Result<()> {
    let Some(path) = recovery_path(slot) else {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "invalid recovery identifier",
        ));
    };
    let bytes = serde_json::to_vec(recovery).map_err(std::io::Error::other)?;
    atomic_write(&path, &bytes)
}

pub fn read_recovery(slot: &str) -> Option<Recovery> {
    fs::read(recovery_path(slot)?)
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
}

pub fn recovery_exists(slot: &str) -> bool {
    recovery_path(slot).is_some_and(|path| path.is_file())
}

pub fn clear_recovery(slot: &str) {
    if let Some(path) = recovery_path(slot) {
        let _ = fs::remove_file(path);
    }
}

/// 列出所有还留着草稿的槽位（升序）。
///
/// 早先只能判断「有没有一份」，多窗口时另外几份既看不到也恢复不了。
pub fn recoverable_slots() -> Vec<String> {
    let Ok(rd) = fs::read_dir(data_dir()) else {
        return Vec::new();
    };
    let mut slots: Vec<String> = rd
        .flatten()
        .filter_map(|e| slot_of_file_name(e.file_name().to_str()?))
        .collect();
    slots.sort();
    slots
}

/// 从文件名里认出槽位号；不是恢复文件就返回 `None`。
///
/// 抽出来是为了能直接测：这里弄错一个字符，崩溃后就恢复
/// 不到草稿（而且完全没有报错）。
pub(crate) fn slot_of_file_name(name: &str) -> Option<String> {
    let slot = name.strip_prefix("recovery-")?.strip_suffix(".json")?;
    valid_recovery_slot(slot).then(|| slot.to_string())
}

fn valid_recovery_slot(slot: &str) -> bool {
    let parts: Vec<_> = slot.split('-').collect();
    matches!(parts.len(), 1 | 3)
        && parts
            .iter()
            .all(|part| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit()))
}

/// 给标签分配跨窗口、跨进程唯一性足够高的草稿标识。
pub fn next_recovery_slot() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};

    static NEXT: AtomicU64 = AtomicU64::new(0);
    let timestamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let sequence = NEXT.fetch_add(1, Ordering::Relaxed);
    format!("{}-{timestamp}-{sequence}", std::process::id())
}
