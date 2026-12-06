//! 历史版本的存放位置：应用数据目录下的 `history/`。

use std::path::Path;

use antheia_io::history::{History, Version};

fn store() -> History {
    History::new(crate::session::data_dir().join("history"))
}

/// 保存成功后在后台记一份，不拖慢保存。
pub fn record(doc: &Path, text: String) {
    let doc = doc.to_path_buf();
    let _ = std::thread::Builder::new().name("antheia-history".into()).spawn(move || {
        let _ = store().record(&doc, &text);
    });
}

pub fn list(doc: &Path) -> Vec<Version> {
    store().list(doc)
}

pub fn load(doc: &Path, at: u64) -> Option<String> {
    store().load(doc, at).ok()
}

pub fn moved(from: &Path, to: &Path) {
    store().moved(from, to);
}
