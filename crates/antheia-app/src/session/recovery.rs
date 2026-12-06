//! 崩溃恢复草稿：按槽位读写 / 清理、可恢复槽位列举与进程内槽位分配。

use super::*;

/// 崩溃恢复的槽位文件路径。
///
/// 必须按槽位分开。早先所有窗口共用一个
/// `recovery.json`，而后台写是互相覆盖的 —— 同时开三个未命名草稿，
/// 崩溃后只剩最后写的那一份，另外两份直接没了。恢复是丢数据的唯一
/// 后手，它自己被覆盖就等于没有。
///
/// 用 slot 编号而不是窗口 id：窗口 id 跨进程会变，而恢复必须是跨进程
/// 的；slot 只要保证同一时刻互不冲突就够。
pub fn recovery_path(slot: usize) -> PathBuf {
    data_dir().join(format!("recovery-{slot}.json"))
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Recovery {
    pub path: Option<String>,
    pub text: String,
    pub cursor: usize,
    pub saved_at: u64,
}

pub fn write_recovery(slot: usize, recovery: &Recovery) {
    if let Ok(bytes) = serde_json::to_vec(recovery) {
        let _ = atomic_write(&recovery_path(slot), &bytes);
    }
}

pub fn read_recovery(slot: usize) -> Option<Recovery> {
    fs::read(recovery_path(slot))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
}

pub fn clear_recovery(slot: usize) {
    let _ = fs::remove_file(recovery_path(slot));
}

/// 列出所有还留着草稿的槽位（升序）。
///
/// 早先只能判断「有没有一份」，多窗口时另外几份既看不到也恢复不了。
pub fn recoverable_slots() -> Vec<usize> {
    let Ok(rd) = fs::read_dir(data_dir()) else {
        return Vec::new();
    };
    let mut slots: Vec<usize> = rd
        .flatten()
        .filter_map(|e| slot_of_file_name(e.file_name().to_str()?))
        .collect();
    slots.sort_unstable();
    slots
}

/// 从文件名里认出槽位号；不是恢复文件就返回 `None`。
///
/// 抽出来是为了能直接测：这里弄错一个字符，崩溃后就恢复
/// 不到草稿（而且完全没有报错）。
pub(crate) fn slot_of_file_name(name: &str) -> Option<usize> {
    name.strip_prefix("recovery-")?.strip_suffix(".json")?.parse().ok()
}

/// 给进程内第 N 个编辑器分配槽位。
///
/// 只在进程内递增、不落盘：槽位只是「同一时刻别撞车」，重启后从头分配
/// 即可（上次留下的文件由 `recoverable_slots` 读出）。
pub fn next_recovery_slot() -> usize {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

/// 清掉槽位（`None` 时什么也不做）。
pub fn clear_recovery_opt(slot: Option<usize>) {
    if let Some(slot) = slot {
        clear_recovery(slot);
    }
}
