//! 窗口截图。
//!
//! ## 为什么用 GDI 而不是 gpui
//!
//! gpui 0.2.2 **没有**「把窗口渲染成位图」的公开 API —— 它的渲染后端
//! （`directx_renderer`）直接往交换链上画，没有回读路径。
//! 所以只能用系统级截图。
//!
//! ## 必须从**屏幕 DC** 截，不能从窗口 DC
//!
//! 这一点实测踩过坑：`GetDC(hwnd)` 拿到的是窗口自己的 DC，而 gpui 是
//! DirectX 渲染，像素在交换链里、由 DWM 合成到屏幕上，**窗口 DC 里是空的**。
//! 从它 `BitBlt` 出来是一张**纯黑图**（实测 1536×864 全是 RGB(0,0,0)）。
//!
//! 正确做法：
//! 1. `GetClientRect` 拿客户区尺寸
//! 2. `ClientToScreen` 拿客户区左上角在屏幕上的位置
//! 3. 从**屏幕 DC**（`GetDC(NULL)`）`BitBlt` 那个矩形
//!
//! 实测这样能拿到真实内容（同一窗口 8 种颜色 vs 窗口 DC 的 1 种）。
//!
//! ## 已知限制
//!
//! - **只截客户区**，不含系统标题栏与边框。
//! - 窗口被遮挡时截到的是**遮挡物** —— 屏幕 DC 拷的是屏幕像素。
//!   `PrintWindow(PW_RENDERFULLCONTENT)` 能截被遮挡的窗口，但它在
//!   D3D 窗口上常给出黑图或过时内容（实测颜色数是屏幕 DC 的一半）。
//!   写作场景里截图时窗口总在前台，这个取舍是有意的。
//! - 高 DPI 下 `GetClientRect` 返回的是物理像素，与屏幕 DC 一致。

/// 截到的图：BGRA8888，每行 `width * 4` 字节，**自上而下**。
pub struct Shot {
    pub width: u32,
    pub height: u32,
    pub bgra: Vec<u8>,
}

impl Shot {
    /// 编码成 PNG。
    ///
    /// 用 `image` crate（项目已有依赖，PDF/图片插入都在用），
    /// 转成 RGBA 再编码 —— `image` 不接受 BGRA 顺序。
    pub fn to_png(&self) -> Result<Vec<u8>, String> {
        let mut rgba = Vec::with_capacity(self.bgra.len());
        for px in self.bgra.chunks_exact(4) {
            rgba.extend_from_slice(&[px[2], px[1], px[0], px[3]]);
        }
        let img: image::RgbaImage =
            image::ImageBuffer::from_raw(self.width, self.height, rgba)
                .ok_or_else(|| "截图尺寸与像素数据不匹配".to_string())?;
        let mut out = std::io::Cursor::new(Vec::new());
        img.write_to(&mut out, image::ImageFormat::Png)
            .map_err(|e| format!("PNG 编码失败: {e}"))?;
        Ok(out.into_inner())
    }
}

#[cfg(windows)]
pub fn capture_window(hwnd: isize) -> Result<Shot, String> {
    use windows::Win32::Foundation::{HWND, POINT};
    use windows::Win32::Graphics::Gdi::{
        BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BitBlt, ClientToScreen, CreateCompatibleBitmap,
        CreateCompatibleDC, DIB_RGB_COLORS, DeleteDC, DeleteObject, GetDC, GetDIBits, ReleaseDC,
        SRCCOPY, SelectObject,
    };
    use windows::Win32::UI::WindowsAndMessaging::GetClientRect;

    let hwnd = HWND(hwnd);

    // SAFETY: 标准 GDI 调用序列；每个句柄都在下面释放。
    unsafe {
        // 1. 客户区尺寸
        let mut rect = windows::Win32::Foundation::RECT::default();
        GetClientRect(hwnd, &mut rect).map_err(|e| format!("取窗口尺寸失败: {e}"))?;
        let w = rect.right - rect.left;
        let h = rect.bottom - rect.top;
        if w <= 0 || h <= 0 {
            return Err(format!("窗口尺寸无效: {w}x{h}"));
        }

        // 2. 客户区左上角在屏幕上的位置。客户区原点相对窗口左上角
        //    还要加上标题栏/边框，必须问系统要，不能假设。
        let mut origin = POINT { x: 0, y: 0 };
        if ClientToScreen(hwnd, &mut origin).as_bool() == false {
            return Err("取窗口屏幕位置失败".into());
        }

        // 3. 从**屏幕** DC 截。见模块注释：窗口自己的 DC 里是空的。
        let screen_dc = GetDC(None);
        if screen_dc.is_invalid() {
            return Err("取屏幕 DC 失败".into());
        }
        let mem_dc = CreateCompatibleDC(screen_dc);
        if mem_dc.is_invalid() {
            ReleaseDC(None, screen_dc);
            return Err("创建内存 DC 失败".into());
        }
        let bitmap = CreateCompatibleBitmap(screen_dc, w, h);
        if bitmap.is_invalid() {
            let _ = DeleteDC(mem_dc);
            ReleaseDC(None, screen_dc);
            return Err("创建位图失败".into());
        }
        let old = SelectObject(mem_dc, bitmap);

        // 源坐标用**屏幕坐标**，因为源 DC 是屏幕 DC。
        let res = BitBlt(mem_dc, 0, 0, w, h, screen_dc, origin.x, origin.y, SRCCOPY);
        if let Err(e) = res {
            SelectObject(mem_dc, old);
            let _ = DeleteObject(bitmap);
            let _ = DeleteDC(mem_dc);
            ReleaseDC(None, screen_dc);
            return Err(format!("BitBlt 失败: {e}"));
        }

        // 4. 自上而下取像素：`biHeight` 取负，省掉一次翻转。
        let mut info = BITMAPINFO::default();
        info.bmiHeader = BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w,
            biHeight: -h,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        };
        let mut buf = vec![0u8; (w as usize) * (h as usize) * 4];
        let got = GetDIBits(
            mem_dc,
            bitmap,
            0,
            h as u32,
            Some(buf.as_mut_ptr() as *mut core::ffi::c_void),
            &mut info,
            DIB_RGB_COLORS,
        );

        SelectObject(mem_dc, old);
        let _ = DeleteObject(bitmap);
        let _ = DeleteDC(mem_dc);
        ReleaseDC(None, screen_dc);

        if got == 0 {
            return Err("GetDIBits 没有拿到像素".into());
        }
        // GetDIBits 在 32bpp + BI_RGB 下把 alpha 留成 0。
        // 全透明会让人以为截图失败，所以统一填成不透明。
        for px in buf.chunks_exact_mut(4) {
            px[3] = 0xFF;
        }
        Ok(Shot {
            width: w as u32,
            height: h as u32,
            bgra: buf,
        })
    }
}

/// 默认的截图目录：`<数据目录>/screenshots`。
pub fn shot_dir() -> std::path::PathBuf {
    crate::session::data_dir().join("screenshots")
}

/// 把截图存成 `screenshot-<时间戳>.png`，返回路径。
pub fn save_png(shot: &Shot) -> Result<std::path::PathBuf, String> {
    let dir = shot_dir();
    std::fs::create_dir_all(&dir).map_err(|e| format!("建目录失败: {e}"))?;
    // 用「年月日-时分秒」而不是 epoch 毫秒：用户在资源管理器里能一眼看懂。
    let stamp = {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        // 本地时间是 UTC+8，但这里不引 chrono，直接算偏移。
        let secs = now as i64 + 8 * 3600;
        let (d, rem) = (secs / 86400, secs % 86400);
        // 从 1970-01-01 起的天数 → 年月日
        let (y, m, day) = civil_from_days(d);
        let (hh, mm, ss) = (rem / 3600, (rem % 3600) / 60, rem % 60);
        format!("{y:04}{m:02}{day:02}-{hh:02}{mm:02}{ss:02}")
    };
    let path = dir.join(format!("screenshot-{stamp}.png"));
    let png = shot.to_png()?;
    std::fs::write(&path, png).map_err(|e| format!("写文件失败: {e}"))?;
    Ok(path)
}

/// 把「1970-01-01 起的天数」换算成年月日（Howard Hinnant 的算法）。
///
/// 不引 `chrono` / `time`：只为了拼一个文件名而加一个日期库，
/// 会让依赖树多出几万行。panic 日志的时间戳也用它（见 `main.rs`）。
pub(crate) fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64; // [0, 146096]
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365; // [0, 399]
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100); // [0, 365]
    let mp = (5 * doy + 2) / 153; // [0, 11]
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32; // [1, 31]
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32; // [1, 12]
    (if m <= 2 { y + 1 } else { y }, m, d)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn date_conversion_is_correct() {
        // 1970-01-01
        assert_eq!(civil_from_days(0), (1970, 1, 1));
        // 2000-01-01
        assert_eq!(civil_from_days(10957), (2000, 1, 1));
        // 2024-02-29（闰日）
        assert_eq!(civil_from_days(19782), (2024, 2, 29));
    }

    #[test]
    fn png_encoding_produces_valid_header() {
        let shot = Shot {
            width: 2,
            height: 2,
            bgra: vec![0xFF; 16],
        };
        let png = shot.to_png().expect("编码应当成功");
        assert!(png.starts_with(b"\x89PNG\r\n\x1a\n"), "必须是合法 PNG");
    }
}
