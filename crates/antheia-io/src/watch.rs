//! 外部文件修改侦测 —— **事件驱动**，不是轮询。
//!
//! ## 为什么必须换掉轮询
//!
//! 早先的实现是「每 2 秒 `fs::metadata` 看一次 mtime，然后重新排一个
//! 2 秒的定时器」。三个问题：
//!
//! 1. **永远在跑**。窗口空闲、用户没碰键盘，进程依然每 2 秒醒一次去
//!    摸磁盘。笔记本上这就是白掉电，而且让进程永远进不了深度空闲。
//! 2. **最坏 2 秒才反应**。用户在别的编辑器里改了文件、切回来，
//!    经常是「什么也没发生」—— 因为还没轮到下一次轮询。
//! 3. **`mtime` 粒度不可靠**。某些文件系统上 mtime 只有秒级精度，
//!    同一秒内「改一次、改回来」在轮询看来完全没变。
//!
//! `notify` 是声明在 `Cargo.toml` 里但**一直没人用**的依赖，本模块用上它。
//!
//! ## 只关心「内容变了」这一件事
//!
//! 编辑器自己的保存也会产生文件事件 —— 如果原样上报，每次 Ctrl+S
//! 都会立刻触发一次「外部修改」提示，自己吓自己。所以：
//!
//! - 事件里带上修改时间，**比我们自己记的时间新**才算外部改动
//! - 目录事件、`Access` 事件一律忽略（只过滤到目标文件）
//! - 一次保存常常产生**多个**事件（截断 + 写入 + 改属性），
//!   靠 debounce 合成一次，否则会弹好几个提示

use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::time::{Duration, SystemTime};

/// 一个被侦测到的外部改动。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExternalChange {
    pub path: PathBuf,
    /// 改动后的修改时间。调用方拿它与自己记录的时间比，
    /// 判断这是不是「我们自己刚保存」造成的。
    pub modified: Option<SystemTime>,
}

/// 一次保存会触发多个事件，等这么久「安静下来」再上报。
///
/// 200ms：比人手速快、比大多数编辑器的写盘序列慢。太短会把
/// 一次保存拆成好几个提示；太长会让用户觉得「反应慢」。
const DEBOUNCE: Duration = Duration::from_millis(200);

/// 空闲时着循环多久醒一次，只为了能看到停止信号。
///
/// 为什么不能无限期等：那样 `Drop for NotifyHandle` 的 `join()`
/// 会等到下一次文件改动才返回 —— 而那可能永远不来。
/// 真机上就是「Ctrl+N 直接卡死」。
const IDLE_POLL: Duration = Duration::from_millis(200);

/// 盯住一个文件的改动。**drop 掉就停止侦测**。
///
/// 侦测跑在独立线程上，不占 UI 线程；`receiver` 由调用方在自己的
/// 事件循环里非阻塞地取（或交给执行器去等）。
pub struct FileWatcher {
    rx: Receiver<ExternalChange>,
    /// 保留 handle：drop 它才能让后台线程停下来
    _stop: NotifyHandle,
    path: PathBuf,
}

impl FileWatcher {
    /// 开始盯 `path` 所在目录，只上报与 `path` 本身有关的事件。
    ///
    /// 监听的是**目录**而不是文件：很多编辑器（包括我们自己）保存时
    /// 是「写临时文件 + 重命名替换」，直接盯文件的话，文件被替换后
    /// 监听就失效了 —— 表现为「第一次保存能被发现，之后就再也发现不了」。
    pub fn watch(path: &Path) -> std::io::Result<Self> {
        let path = path.to_path_buf();
        let dir = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from("."));
        let (tx, rx) = channel();
        let stop = NotifyHandle::spawn(dir, path.clone(), tx)?;
        Ok(Self {
            rx,
            _stop: stop,
            path,
        })
    }

    /// 被侦测的文件。
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// 非阻塞取一个改动（没有就返回 `None`）。
    ///
    /// 调用方每帧调一次即可 —— 这是一个 `try_recv`，空闲时几乎零成本。
    pub fn try_recv(&self) -> Option<ExternalChange> {
        self.rx.try_recv().ok()
    }
}

/// 后台线程的停止把手。
struct NotifyHandle {
    stop_tx: std::sync::mpsc::Sender<()>,
    join: Option<std::thread::JoinHandle<()>>,
}

impl NotifyHandle {
    fn spawn(
        dir: PathBuf,
        target: PathBuf,
        tx: std::sync::mpsc::Sender<ExternalChange>,
    ) -> std::io::Result<Self> {
        use notify::{RecursiveMode, Watcher as _};

        let (raw_tx, raw_rx) = channel::<notify::Result<notify::Event>>();
        let mut watcher = notify::recommended_watcher(move |res| {
            // 发送失败说明接收端已经没了（正在关闭），忽略即可
            let _ = raw_tx.send(res);
        })
        .map_err(|e| std::io::Error::other(e.to_string()))?;
        watcher
            .watch(&dir, RecursiveMode::NonRecursive)
            .map_err(|e| std::io::Error::other(e.to_string()))?;

        let (stop_tx, stop_rx) = channel::<()>();
        let join = std::thread::Builder::new()
            .name("antheia-file-watch".into())
            .spawn(move || {
                // `watcher` 必须活在这个线程里，drop 了侦测就停了
                let _watcher = watcher;
                let mut pending: Option<ExternalChange> = None;
                loop {
                    // 有待上报的改动时用「带超时的收」来等 debounce，
                    // 否则无限期等待（**不轮询**，线程真正睡着）
                    // ⚠️ 这里**不能用无超时的 `recv()`**。
                    //
                    // 无超演示的话，线程会一直睡在 `recv()` 上，而停止信号
                    // 只在**下一条文件事件到来后**才被看到。于是
                    // `Drop for NotifyHandle` 里的 `join()` 会无限期等下去 —— 真机上
                    // 表现为「Ctrl+N 直接卡死」：新标签要停掉旧的 watcher。
                    //
                    // 带超时就能周期性醒来看一眼停止信号。空闲时每 200ms
                    // 醒一次，开销可忽略（不碰磁盘，只是一次系统调用），
                    // 而且这个线程一个文档只有一条。
                    let recv = raw_rx.recv_timeout(IDLE_POLL);
                    match recv {
                        Ok(Ok(event)) => {
                            if let Some(change) = change_from_event(&event, &target) {
                                // 合成：把最后一个改动留着，等安静了再发
                                pending = Some(match pending.take() {
                                    Some(mut prev) => {
                                        prev.modified = change.modified;
                                        prev
                                    }
                                    None => change,
                                });
                            }
                        }
                        Ok(Err(_)) => {} // 侦测错误（权限/被删）忽略，不影响编辑
                        Err(RecvTimeoutError::Timeout) => {
                            // 两种超时共用一个分支，靠 `pending` 区分：
                            //
                            // * 有待上报的改动 → 这是 debounce 窗口到了，上报；
                            // * 没有 → 空闲超时，什么都不做，回到循环顶
                            //   再看停止信号（这就是改成 `recv_timeout` 的目的）。
                            if let Some(c) = pending.take()
                                && tx.send(c).is_err()
                            {
                                break; // 调用方没了
                            }
                        }
                        Err(RecvTimeoutError::Disconnected) => break,
                    }
                    // 停止信号优先：每轮都看一眼
                    if stop_rx.try_recv().is_ok() {
                        break;
                    }
                }
            })
            .map_err(std::io::Error::other)?;

        Ok(Self {
            stop_tx,
            join: Some(join),
        })
    }
}

impl Drop for NotifyHandle {
    fn drop(&mut self) {
        // 先发停止信号（可能已经把接收端 drop 了，失败也无所谓），
        // 后台线程会从 recv 的 Err 分支退出
        let _ = self.stop_tx.send(());
        if let Some(j) = self.join.take() {
            // join 可能阻塞一会儿（线程正睡在 debounce 窗口里），
            // 但最长就是一个 DEBOUNCE，可以接受
            let _ = j.join();
        }
    }
}

/// 从一个 notify 事件里提取「目标文件被改了」的信息。
///
/// 过滤规则（每一条都对应一类误报）：
/// - 路径必须是**目标文件本身**（监听的是目录，同目录别的文件不算）
/// - 事件类型必须含 `Modify` 或 `Create`（`Access` 是读文件，不算改）
/// - 文件名比较用规范化后的路径，避免 `.\a.md` 与 `a.md` 不等
fn change_from_event(event: &notify::Event, target: &Path) -> Option<ExternalChange> {
    use notify::EventKind;
    let is_write = matches!(
        event.kind,
        EventKind::Modify(_) | EventKind::Create(_) | EventKind::Remove(_)
    );
    if !is_write {
        return None;
    }
    // 事件路径里有一个与我们目标一致才算
    let hit = event.paths.iter().any(|p| same_file(p, target));
    if !hit {
        return None;
    }
    let modified = std::fs::metadata(target).and_then(|m| m.modified()).ok();
    Some(ExternalChange {
        path: target.to_path_buf(),
        modified,
    })
}

/// 两个路径是否指同一个文件。先比字面，再退化到「文件名相同」，
/// 因为 notify 在不同平台上给的路径形式不一致（有时是 8.3 短名、
/// 有时带 `\\?\` 前缀）。
fn same_file(a: &Path, b: &Path) -> bool {
    if a == b {
        return true;
    }
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(ca), Ok(cb)) => ca == cb,
        _ => a.file_name().is_some_and(|n| Some(n) == b.file_name()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_file_matches_literally_and_by_name() {
        let a = Path::new("docs/a.md");
        let b = Path::new("./docs/a.md");
        // canonicalize 对不存在的路径会失败，此时退化到文件名比较
        assert!(same_file(a, b), "文件名相同应当算命中");
        assert!(!same_file(a, Path::new("docs/b.md")), "文件名不同不该命中");
        assert!(same_file(a, a), "同一个路径必须命中");
    }

    #[test]
    fn non_write_events_are_ignored() {
        let target = PathBuf::from("x.md");
        // 只有 Access 的事件不算「被改了」—— 否则我们自己读文件
        // 都会触发「外部修改」提示
        let ev = notify::Event {
            kind: notify::EventKind::Access(notify::event::AccessKind::Read),
            paths: vec![target.clone()],
            attrs: Default::default(),
        };
        assert!(change_from_event(&ev, &target).is_none(), "读文件不该算改动");
    }

    #[test]
    fn events_for_other_files_are_ignored() {
        let target = PathBuf::from("target.md");
        let ev = notify::Event {
            kind: notify::EventKind::Modify(notify::event::ModifyKind::Any),
            paths: vec![PathBuf::from("other.md")],
            attrs: Default::default(),
        };
        // 监听的是目录，同目录下的其它文件改动必须被过滤掉
        assert!(change_from_event(&ev, &target).is_none());
    }

    #[test]
    fn a_modify_event_for_the_target_is_reported() {
        let dir = std::env::temp_dir().join(format!("antheia-watch-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("note.md");
        std::fs::write(&file, "hi").unwrap();
        let ev = notify::Event {
            kind: notify::EventKind::Modify(notify::event::ModifyKind::Any),
            paths: vec![file.clone()],
            attrs: Default::default(),
        };
        let c = change_from_event(&ev, &file).expect("目标文件被改应当上报");
        assert_eq!(c.path, file);
        assert!(c.modified.is_some(), "应当带上 mtime");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 端到端：真的改文件，真的收到事件。
    ///
    /// 这条是**唯一能证明「事件驱动真的工作」**的测试 —— 上面几条
    /// 都只测了纯函数。会睡最多几百毫秒，所以单独一条。
    #[test]
    fn a_real_write_is_detected() {
        let dir = std::env::temp_dir().join(format!("antheia-watch-e2e-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("note.md");
        std::fs::write(&file, "before").unwrap();

        let w = FileWatcher::watch(&file).expect("应当能开始侦测");
        // 等侦测器真正就绪（不同平台上注册需要一点时间）
        std::thread::sleep(Duration::from_millis(150));
        std::fs::write(&file, "after").unwrap();

        // debounce 200ms + 余量
        let mut got = None;
        for _ in 0..40 {
            std::thread::sleep(Duration::from_millis(25));
            if let Some(c) = w.try_recv() {
                got = Some(c);
                break;
            }
        }
        assert!(got.is_some(), "真实写入必须被侦测到");
        assert_eq!(got.unwrap().path, file);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod drop_tests {
    use super::*;

    /// **drop 一个 watcher 必须很快返回**（回归测试）。
    ///
    /// 这条测的是真机上一个致命 bug：后台线程用**无超时的 `recv()`** 等文件
    /// 事件，而停止信号只有在「下一条事件到来」时才被看到。于是
    /// `Drop for NotifyHandle` 的 `join()` 会一直等下去 —— 文件不动就永不
    /// 返回。真机表现是「Ctrl+N（新建标签）直接卡死」：换文档要停掉旧
    /// watcher。
    ///
    /// 用一个真实文件（watcher 要读目录）但没有后续改动，然后测 drop 耗时。
    /// 阈值取 3 秒：修好后实测在 200ms 量级（`IDLE_POLL`），离阈值很远；
    /// 而 bug 状态下是**永不返回**。
    #[test]
    fn dropping_a_watcher_returns_promptly() {
        let dir = std::env::temp_dir().join(format!("antheia-watch-drop-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("doc.md");
        std::fs::write(&file, "# hi\n").unwrap();

        let watcher = FileWatcher::watch(&file).expect("watcher 应该能起来");
        let start = std::time::Instant::now();
        drop(watcher);
        let took = start.elapsed();

        let _ = std::fs::remove_dir_all(&dir);
        assert!(
            took < std::time::Duration::from_secs(3),
            "drop watcher 花了 {took:?} —— 后台线程大概又卡在无超时的 recv 上了"
        );
    }
}
