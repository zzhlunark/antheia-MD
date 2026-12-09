//! 文件的本地历史版本。每次保存留一份快照（压缩存放），放在应用数据目录里，不碰文档所在的文件夹。
//!
//! - 和上一份一样的不存；
//! - 自动保存很频繁：离上一份不到五分钟时覆盖上一份，而不是再存一份；
//! - 留得越久越稀：一天内全留，一个月内每小时一份，再早每天一份，总数不超过 200。

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

const MERGE_MS: u64 = 5 * 60 * 1000;
const HOUR_MS: u64 = 3600 * 1000;
const DAY_MS: u64 = 24 * HOUR_MS;
const MAX: usize = 200;
static WRITE_LOCK: Mutex<()> = Mutex::new(());

/// 一份快照。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Version {
    /// 保存时刻（Unix 毫秒）。
    pub at: u64,
    /// 压缩后的大小（字节）。
    pub size: u64,
}

/// 历史版本的存放处。
#[derive(Debug, Clone)]
pub struct History {
    root: PathBuf,
}

impl History {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        History { root: root.into() }
    }

    fn dir(&self, doc: &Path) -> PathBuf {
        let mut key = crate::plain_path(doc).to_string_lossy().into_owned();
        if cfg!(windows) {
            key = key.to_lowercase();
        }
        // FNV-1a：稳定、够用，不必引入哈希库。
        let hash = key.bytes().fold(0xcbf29ce484222325u64, |h, b| (h ^ b as u64).wrapping_mul(0x100000001b3));
        self.root.join(format!("{hash:016x}"))
    }

    /// `doc` 的所有快照，新的在前。
    pub fn list(&self, doc: &Path) -> Vec<Version> {
        let Ok(rd) = std::fs::read_dir(self.dir(doc)) else { return Vec::new() };
        let mut out: Vec<Version> = rd
            .flatten()
            .filter_map(|e| {
                let name = e.file_name();
                let at = name.to_str()?.strip_suffix(".gz")?.parse().ok()?;
                Some(Version { at, size: e.metadata().map_or(0, |m| m.len()) })
            })
            .collect();
        out.sort_by(|a, b| b.at.cmp(&a.at));
        out
    }

    /// 读出一份快照的全文。
    pub fn load(&self, doc: &Path, at: u64) -> std::io::Result<String> {
        let bytes = std::fs::read(self.dir(doc).join(format!("{at}.gz")))?;
        let mut text = String::new();
        flate2::read::GzDecoder::new(&bytes[..]).read_to_string(&mut text)?;
        Ok(text)
    }

    /// 保存后记一份。
    pub fn record(&self, doc: &Path, text: &str) -> std::io::Result<()> {
        self.record_at(doc, text, now())
    }

    /// 同 [`record`](Self::record)，时刻由调用方给（测试用）。
    pub fn record_at(&self, doc: &Path, text: &str, at: u64) -> std::io::Result<()> {
        let _guard = WRITE_LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let dir = self.dir(doc);
        std::fs::create_dir_all(&dir)?;
        let list = self.list(doc);
        if let Some(last) = list.first() {
            if self.load(doc, last.at).is_ok_and(|t| t == text) {
                return Ok(());
            }
            // 离上一份很近，且上一份不是唯一的一份：覆盖它。
        }
        let last_at = list.first().map(|version| version.at);
        let snapshot_at = match last_at {
            Some(last) => at.max(last.checked_add(1).ok_or_else(|| {
                std::io::Error::new(
                    std::io::ErrorKind::AlreadyExists,
                    "history timestamp is exhausted",
                )
            })?),
            None => at,
        };
        let merge_last = list
            .first()
            .filter(|last| snapshot_at.saturating_sub(last.at) < MERGE_MS && list.len() > 1)
            .map(|last| last.at);
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        gz.write_all(text.as_bytes())?;
        let bytes = gz.finish()?;
        let tmp = write_snapshot_temp(&dir, snapshot_at, &bytes)?;
        let snapshot_at = publish_snapshot(&tmp, &dir, snapshot_at)?;
        std::fs::write(dir.join("path.txt"), crate::plain_path(doc).to_string_lossy().as_bytes())?;
        if let Some(previous_at) = merge_last {
            std::fs::remove_file(dir.join(format!("{previous_at}.gz")))?;
        }
        self.thin(doc, snapshot_at)
    }

    /// 按「越久越稀」删掉多余的快照。
    fn thin(&self, doc: &Path, now: u64) -> std::io::Result<()> {
        let dir = self.dir(doc);
        let mut seen = std::collections::HashSet::new();
        for (i, v) in self.list(doc).into_iter().enumerate() {
            let age = now.saturating_sub(v.at);
            let bucket = if age < DAY_MS { None } else if age < 30 * DAY_MS { Some(v.at / HOUR_MS) } else { Some(1 << 40 | v.at / DAY_MS) };
            let keep = i < MAX && bucket.is_none_or(|b| seen.insert(b));
            if !keep {
                std::fs::remove_file(dir.join(format!("{}.gz", v.at)))?;
            }
        }
        Ok(())
    }

    /// 文件改名或移动后，历史跟着走。
    pub fn moved(&self, from: &Path, to: &Path) {
        let _ = self.try_moved(from, to);
    }

    /// 文件改名或移动后，历史跟着走，并报告任何失败。
    pub fn try_moved(&self, from: &Path, to: &Path) -> std::io::Result<()> {
        let _guard = WRITE_LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let (a, b) = (self.dir(from), self.dir(to));
        if a == b || !a.exists() {
            return Ok(());
        }
        if b.exists() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::AlreadyExists,
                "history already exists for the destination document",
            ));
        }
        std::fs::rename(&a, &b)?;
        std::fs::write(b.join("path.txt"), crate::plain_path(to).to_string_lossy().as_bytes())
    }
}

fn publish_snapshot(tmp: &Path, dir: &Path, requested: u64) -> std::io::Result<u64> {
    let mut at = requested;
    loop {
        let target = dir.join(format!("{at}.gz"));
        match std::fs::hard_link(tmp, &target) {
            Ok(()) => {
                let _ = std::fs::remove_file(tmp);
                return Ok(at);
            }
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                let Some(next) = at.checked_add(1) else {
                    let _ = std::fs::remove_file(tmp);
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::AlreadyExists,
                        "history timestamp is exhausted",
                    ));
                };
                at = next;
            }
            Err(error) => {
                let _ = std::fs::remove_file(tmp);
                return Err(error);
            }
        }
    }
}

fn write_snapshot_temp(dir: &Path, at: u64, bytes: &[u8]) -> std::io::Result<PathBuf> {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(0);

    let (path, mut file) = loop {
        let nonce = NEXT.fetch_add(1, Ordering::Relaxed);
        let path = dir.join(format!(".{at}.{}.{}.tmp", std::process::id(), nonce));
        match std::fs::OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(file) => break (path, file),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error),
        }
    };
    let result = (|| -> std::io::Result<()> {
        file.write_all(bytes)?;
        file.sync_all()?;
        Ok(())
    })();
    drop(file);
    if let Err(error) = result {
        let _ = std::fs::remove_file(&path);
        return Err(error);
    }
    Ok(path)
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}
