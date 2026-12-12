//! 远程图片下载：连接 5 秒、总计 15 秒超时，最大 32 MB。

use std::io::Read;
use std::sync::OnceLock;
use std::time::Duration;

use zed_reqwest::blocking::Client;

const MAX_DOWNLOAD: u64 = 32 * 1024 * 1024;

fn client() -> Option<&'static Client> {
    static CLIENT: OnceLock<Option<Client>> = OnceLock::new();
    CLIENT
        .get_or_init(|| {
            Client::builder()
                .connect_timeout(Duration::from_secs(5))
                .timeout(Duration::from_secs(15))
                .user_agent(concat!("antheia-md/", env!("CARGO_PKG_VERSION")))
                .build()
                .ok()
        })
        .as_ref()
}

/// 下载 `url` 的全部字节。
pub(crate) fn get(url: &str) -> Result<Vec<u8>, String> {
    let client = client().ok_or("网络不可用")?;
    let resp = client.get(url).send().map_err(|e| format!("请求失败：{e}"))?;
    if !resp.status().is_success() {
        return Err(format!("HTTP {}", resp.status()));
    }
    let mut buf = Vec::new();
    resp.take(MAX_DOWNLOAD + 1).read_to_end(&mut buf).map_err(|e| e.to_string())?;
    if buf.len() as u64 > MAX_DOWNLOAD {
        return Err("图片过大".into());
    }
    Ok(buf)
}

/// GET 一个小文本资源（检查更新用），超过 `max` 字节即报错，不读完整个响应。
pub fn get_text(url: &str, max: u64) -> Result<String, String> {
    let buf = get_bytes(url, max)?;
    String::from_utf8(buf).map_err(|_| "响应不是 UTF-8".into())
}

fn get_bytes(url: &str, max: u64) -> Result<Vec<u8>, String> {
    get_bounded(url, max, client().ok_or("网络不可用")?)
}

pub fn download(url: &str, max: u64) -> Result<Vec<u8>, String> {
    static CLIENT: OnceLock<Option<Client>> = OnceLock::new();
    let client = CLIENT
        .get_or_init(|| {
            Client::builder()
                .connect_timeout(Duration::from_secs(5))
                .timeout(Duration::from_secs(180))
                .user_agent(concat!("antheia-md/", env!("CARGO_PKG_VERSION")))
                .build()
                .ok()
        })
        .as_ref()
        .ok_or("网络不可用")?;
    get_bounded(url, max, client)
}

fn get_bounded(url: &str, max: u64, client: &Client) -> Result<Vec<u8>, String> {
    let resp = client.get(url).send().map_err(|error| format!("请求失败：{error}"))?;
    if !resp.status().is_success() {
        return Err(format!("HTTP {}", resp.status()));
    }
    if resp.content_length().is_some_and(|size| size > max) {
        return Err("响应过大".into());
    }
    let mut buf = Vec::new();
    resp.take(max.saturating_add(1))
        .read_to_end(&mut buf)
        .map_err(|error| format!("读取失败：{error}"))?;
    if buf.len() as u64 > max {
        return Err("响应过大".into());
    }
    Ok(buf)
}
