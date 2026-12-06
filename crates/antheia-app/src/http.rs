//! 远程图片的 HTTP 拉取。
//!
//! ## 为什么是 blocking 客户端，而不是 gpui 的 `HttpClient` trait
//!
//! gpui 的 `HttpClient::send` 返回的 future 在**前台执行器**上 poll，
//! 在里面做阻塞 I/O 会卡住 UI；要正确接 trait 得把 tokio 桥进来，
//! 为一张图片不值得。本项目所有重活（数学 / Mermaid / 位图解码）都在
//! `background_executor` 的普通线程上做，`reqwest::blocking` 自带
//! 运行时线程，正好落进同一个模式 —— 编辑路径直接用阻塞客户端，
//! 不安装 trait 实现。
//!
//! ## 客户端是进程级单例，测试环境不安装
//!
//! `install()` 只在 `main` 里调。不调（无头测试）时 `fetch_image`
//! 立刻返回 `Err`，测试永远不会碰网络 —— 无头环境装真客户端的话，
//! 一画含远程图的文档就会发起真实请求，测试既慢又不可靠。

use std::io::Read;
use std::sync::OnceLock;
use std::time::Duration;

use zed_reqwest::blocking::Client;

/// 连接超时。TLS 握手 5 秒还完不成的网络，用户多半也知道自己在离线。
const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
/// 整次下载的总超时（含读体）。远程图片是「锦上添花」的资源，
/// 等它不该超过十几秒 —— 期间那一块一直显示源码，不打扰别处。
const TOTAL_TIMEOUT: Duration = Duration::from_secs(15);
/// 单张图的字节上限，与本地 `read_asset` 同一档。更大的图
/// 解码后也进不了 64MiB 位图缓存，先在下载这一步拦掉。
pub(crate) const MAX_DOWNLOAD_BYTES: u64 = 32 * 1024 * 1024;

static CLIENT: OnceLock<Option<Client>> = OnceLock::new();

/// 安装真正的 HTTP 客户端。只在 `main` 里调一次。
///
/// 构建失败（TLS 初始化出问题）不 panic：装成 `None`，远程图片
/// 退化为「一直显示源码」，编辑器其余功能不受影响。
pub fn install() {
    let client = Client::builder()
        .connect_timeout(CONNECT_TIMEOUT)
        .timeout(TOTAL_TIMEOUT)
        .user_agent(concat!("antheia-md/", env!("CARGO_PKG_VERSION")))
        .build();
    let _ = CLIENT.set(client.ok());
}

fn client() -> Option<&'static Client> {
    CLIENT.get().and_then(|c| c.as_ref())
}

/// 拉一张图，返回**原始字节**（未解码 —— 解码在 media/raster.rs，按内容嗅探
/// 走位图或 SVG 两条路）。
pub(crate) fn fetch_image(url: &str) -> Result<Vec<u8>, String> {
    let Some(client) = client() else {
        return Err("网络不可用".into());
    };
    let response = client.get(url).send().map_err(|e| format!("请求失败：{e}"))?;
    if !response.status().is_success() {
        return Err(format!("HTTP {}", response.status()));
    }
    // Content-Length 只是省流量的预检（服务器可以谎报/不报），
    // 真正的硬上限在 `read_capped`。
    if let Some(len) = response.content_length()
        && len > MAX_DOWNLOAD_BYTES
    {
        return Err(format!("Image exceeds {MAX_DOWNLOAD_BYTES}-byte limit"));
    }
    read_capped(response, MAX_DOWNLOAD_BYTES)
}

/// 从任意 reader 读至多 `max` 字节；**超出即报错，不截断** ——
/// 截断的图片解出来是半张花屏，宁可明确失败。
pub(crate) fn read_capped(reader: impl Read, max: u64) -> Result<Vec<u8>, String> {
    let mut buf = Vec::new();
    reader
        .take(max + 1)
        .read_to_end(&mut buf)
        .map_err(|e| e.to_string())?;
    if buf.len() as u64 > max {
        return Err(format!("Image exceeds {max}-byte limit"));
    }
    Ok(buf)
}

/// GET 一个小文本资源（自动更新检查用）。与 `fetch_image` 共用
/// 同一个客户端 —— User-Agent 已带版本号，GitHub API 没有 UA 会直接 403。
/// 只用于 KB 级响应，不做流量预检。
pub(crate) fn get_text(url: &str) -> Result<String, String> {
    let Some(client) = client() else {
        return Err("网络不可用".into());
    };
    let response = client.get(url).send().map_err(|e| format!("请求失败：{e}"))?;
    if !response.status().is_success() {
        return Err(format!("HTTP {}", response.status()));
    }
    response.text().map_err(|e| format!("读取失败：{e}"))
}

/// 内容嗅探：远程地址没有扩展名可看，只能看字节。
///
/// `<svg` 直接认；`<?xml` 开头还得在头部里真找到 `<svg` 才认
/// （XML 不一定画图）。解码器本身按内容嗅探格式，所以这个判定
/// 只用于「走位图解码还是走 SVG 光栅化」的分岔。
pub(crate) fn looks_like_svg(bytes: &[u8]) -> bool {
    let head = &bytes[..bytes.len().min(512)];
    head.starts_with(b"<svg")
        || (head.starts_with(b"<?xml") && head.windows(4).any(|w| w == b"<svg"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn read_capped_rejects_oversized_input_instead_of_truncating() {
        let data = vec![0u8; 100];
        assert_eq!(read_capped(&data[..], 100).unwrap().len(), 100);
        assert!(read_capped(&data[..], 99).is_err(), "超出上限必须报错");
        assert_eq!(read_capped(&data[..50], 100).unwrap().len(), 50);
        // 空输入在限额内是 Ok（0 字节会在解码那一步报错）
        assert_eq!(read_capped(std::io::empty(), 0).unwrap().len(), 0);
    }

    #[test]
    fn svg_sniffing_only_matches_markup() {
        let png = [0x89u8, b'P', b'N', b'G', 0x0d, 0x0a];
        assert!(!looks_like_svg(&png));
        assert!(looks_like_svg(b"<svg xmlns=\"...\"></svg>"));
        assert!(looks_like_svg(b"<?xml version=\"1.0\"?>\n<svg ...>"));
        // XML 但不是 SVG
        assert!(!looks_like_svg(b"<?xml version=\"1.0\"?><root/>"));
        assert!(!looks_like_svg(b""));
        // `<?xml` 头部片段里没有 `<svg` 也不能认
        assert!(!looks_like_svg(b"<?xml version=\"1.0\"?><!DOCTYPE svg"));
    }

    #[test]
    fn fetch_without_client_fails_fast_and_never_touches_network() {
        // 测试进程不调 install()，客户端是 None
        assert!(client().is_none());
        let err = fetch_image("https://example.invalid/a.png").unwrap_err();
        assert!(err.contains("网络不可用"), "{err}");
    }

    /// 真机冒烟：`cargo test -p antheia-app -- --ignored` 手动跑。
    /// 默认 ignore —— 单测永远不碰网络。验证整条真链路：
    /// 客户端构建（TLS/证书库）→ 下载 → 内容嗅探 → 解码出位图。
    #[test]
    #[ignore]
    fn real_network_smoke() {
        install();
        let bytes = fetch_image("https://rust-lang.org/static/images/rust-logo-blk.svg")
            .expect("下载失败");
        assert!(!bytes.is_empty());
        assert!(looks_like_svg(&bytes), "SVG 嗅探失败");
        // 真字节走一遍解码（resvg 光栅化那条路）
        let bitmap = crate::media::test_decode_remote(&bytes, 600).expect("解码失败");
        assert!(bitmap.width > 10.0 && bitmap.height > 10.0);
        // 二进制不被嗅探误判
        assert!(!looks_like_svg(&[0x89u8, b'P', b'N', b'G']));
    }
}
