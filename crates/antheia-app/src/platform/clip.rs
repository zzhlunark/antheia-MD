//! 读剪贴板里的图片。先找 "PNG" 格式（浏览器、截图工具会放，带透明）；没有再读 CF_DIB，
//! 补上 BMP 文件头后转成 PNG。

use windows::Win32::Foundation::HGLOBAL;
use windows::Win32::System::DataExchange::{CloseClipboard, GetClipboardData, IsClipboardFormatAvailable, OpenClipboard, RegisterClipboardFormatW};
use windows::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};
use windows::core::w;

/// CF_DIB。
const CF_DIB: u32 = 8;

pub fn image() -> Option<(Vec<u8>, &'static str)> {
    unsafe {
        let png = RegisterClipboardFormatW(w!("PNG"));
        let format = if png != 0 && IsClipboardFormatAvailable(png).is_ok() {
            png
        } else if IsClipboardFormatAvailable(CF_DIB).is_ok() {
            CF_DIB
        } else {
            return None;
        };
        OpenClipboard(None).ok()?;
        let bytes = (|| {
            let handle = GetClipboardData(format).ok()?;
            let handle = HGLOBAL(handle.0 as *mut core::ffi::c_void);
            let ptr = GlobalLock(handle) as *const u8;
            if ptr.is_null() {
                return None;
            }
            let data = std::slice::from_raw_parts(ptr, GlobalSize(handle)).to_vec();
            let _ = GlobalUnlock(handle);
            Some(data)
        })();
        let _ = CloseClipboard();
        let bytes = bytes?;
        if format == png {
            return Some((bytes, "png"));
        }
        dib_to_png(&bytes).map(|b| (b, "png"))
    }
}

/// DIB（没有文件头的 BMP）→ PNG。
fn dib_to_png(dib: &[u8]) -> Option<Vec<u8>> {
    if dib.len() < 40 {
        return None;
    }
    let header = u32::from_le_bytes(dib[0..4].try_into().ok()?) as usize;
    let bits = u16::from_le_bytes(dib[14..16].try_into().ok()?);
    let used = u32::from_le_bytes(dib[32..36].try_into().ok()?) as usize;
    let compression = u32::from_le_bytes(dib[16..20].try_into().ok()?);
    let palette = if bits <= 8 { (if used == 0 { 1usize << bits } else { used }) * 4 } else { 0 };
    // BI_BITFIELDS 在 40 字节头后面跟三个掩码。
    let masks = if compression == 3 && header == 40 { 12 } else { 0 };
    let offset = 14 + header + masks + palette;
    let mut bmp = Vec::with_capacity(14 + dib.len());
    bmp.extend_from_slice(b"BM");
    bmp.extend_from_slice(&((14 + dib.len()) as u32).to_le_bytes());
    bmp.extend_from_slice(&[0; 4]);
    bmp.extend_from_slice(&(offset as u32).to_le_bytes());
    bmp.extend_from_slice(dib);
    let img = image::load_from_memory_with_format(&bmp, image::ImageFormat::Bmp).ok()?;
    let mut out = std::io::Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Png).ok()?;
    Some(out.into_inner())
}
