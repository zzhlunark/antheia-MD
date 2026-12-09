//! 历史版本的存放位置：应用数据目录下的 `history/`。

use std::path::{Path, PathBuf};
use std::sync::{OnceLock, mpsc};

use antheia_io::history::{History, Version};

enum HistoryRequest {
    Record(PathBuf, PathBuf, String, Box<dyn FnOnce(String) + Send>),
    Move(PathBuf, PathBuf, PathBuf, Box<dyn FnOnce(String) + Send>),
    Flush(mpsc::SyncSender<()>),
}

fn store() -> History {
    History::new(crate::session::data_dir().join("history"))
}

fn writer() -> Option<&'static mpsc::Sender<HistoryRequest>> {
    static WRITER: OnceLock<Option<mpsc::Sender<HistoryRequest>>> = OnceLock::new();
    WRITER.get_or_init(|| {
        let (sender, receiver) = mpsc::channel();
        match std::thread::Builder::new()
            .name("antheia-history".into())
            .spawn(move || {
                while let Ok(request) = receiver.recv() {
                    let (result, report) = match request {
                        HistoryRequest::Record(root, path, text, report) => {
                            (Some(History::new(root).record(&path, &text)), Some(report))
                        }
                        HistoryRequest::Move(root, from, to, report) => {
                            (Some(History::new(root).try_moved(&from, &to)), Some(report))
                        }
                        HistoryRequest::Flush(done) => {
                            let _ = done.send(());
                            continue;
                        }
                    };
                    if let (Some(Err(error)), Some(report)) = (result, report) {
                        report(format!("历史版本操作失败：{error}"));
                    }
                }
            })
        {
            Ok(_) => Some(sender),
            Err(error) => {
                eprintln!("历史版本后台任务启动失败：{error}");
                None
            }
        }
    }).as_ref()
}

/// 保存成功后在单一后台队列里记一份，按请求顺序执行。
pub fn record(doc: &Path, text: String, report: impl FnOnce(String) + Send + 'static) {
    let root = crate::session::data_dir().join("history");
    let request = HistoryRequest::Record(root, doc.to_path_buf(), text, Box::new(report));
    send(request);
}

fn send(request: HistoryRequest) {
    let Some(writer) = writer() else {
        report_failure(request, "历史版本写入线程不可用".into());
        return;
    };
    if let Err(error) = writer.send(request) {
        report_failure(error.0, "历史版本任务投递失败".into());
    }
}

fn report_failure(request: HistoryRequest, error: String) {
    match request {
        HistoryRequest::Record(_, _, _, report) | HistoryRequest::Move(_, _, _, report) => report(error),
        HistoryRequest::Flush(done) => {
            let _ = done.send(());
        }
    }
}

pub fn flush() {
    let (sender, receiver) = mpsc::sync_channel(0);
    send(HistoryRequest::Flush(sender));
    let _ = receiver.recv();
}

pub fn list(doc: &Path) -> Vec<Version> {
    flush();
    store().list(doc)
}

pub fn load(doc: &Path, at: u64) -> Option<String> {
    flush();
    store().load(doc, at).ok()
}

pub fn moved(from: &Path, to: &Path, report: impl FnOnce(String) + Send + 'static) {
    let root = crate::session::data_dir().join("history");
    let request = HistoryRequest::Move(root, from.to_path_buf(), to.to_path_buf(), Box::new(report));
    send(request);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn queued_records_are_complete_and_flush_waits_for_the_writer() {
        let doc = std::env::temp_dir().join(format!(
            "antheia-history-queue-{}-{:?}.md",
            std::process::id(),
            std::thread::current().id()
        ));
        for index in 0..24 {
            record(&doc, format!("snapshot-{index}"), |_| {});
        }

        flush();

        let versions = list(&doc);
        assert!(!versions.is_empty());
        for version in &versions {
            assert!(load(&doc, version.at).unwrap().starts_with("snapshot-"));
        }
        assert_eq!(load(&doc, versions[0].at).as_deref(), Some("snapshot-23"));
    }
}
