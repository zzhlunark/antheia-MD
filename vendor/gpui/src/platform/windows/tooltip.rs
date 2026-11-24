use crate::{Bounds, Pixels, Rgba, TooltipText};
use windows::{
    Win32::{
        Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM},
        Graphics::Gdi::{ClientToScreen, GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint},
        UI::{
            Controls::*,
            Shell::{DefSubclassProc, SetWindowSubclass},
            WindowsAndMessaging::*,
        },
    },
    core::{Error, PWSTR, Result, w},
};

pub(super) struct NativeTooltip {
    hwnd: HWND,
    tool: TTTOOLINFOW,
    text: Vec<u16>,
    last: Option<(TooltipText, RECT, f32)>,
}

impl NativeTooltip {
    pub(super) fn new(owner: HWND) -> Result<Self> {
        unsafe {
            InitCommonControlsEx(&INITCOMMONCONTROLSEX {
                dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32,
                dwICC: ICC_WIN95_CLASSES,
            })
            .ok()?;
            let hwnd = CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST | WS_EX_TRANSPARENT,
                TOOLTIPS_CLASSW,
                w!(""),
                WS_POPUP | WINDOW_STYLE(TTS_NOPREFIX),
                0, 0, 0, 0,
                Some(owner), None, None, None,
            )?;
            let mut tooltip = Self {
                hwnd,
                tool: TTTOOLINFOW {
                    cbSize: size_of::<TTTOOLINFOW>() as u32,
                    uFlags: TTF_TRACK | TTF_ABSOLUTE | TTF_TRANSPARENT,
                    hwnd: owner,
                    uId: 1,
                    ..Default::default()
                },
                text: vec![0],
                last: None,
            };
            tooltip.tool.lpszText = PWSTR(tooltip.text.as_mut_ptr());
            SetWindowSubclass(hwnd, Some(passthrough), 1, 0).ok()?;
            SetWindowTheme(hwnd, w!(""), w!(""))?;
            if tooltip.message(TTM_ADDTOOLW, 0, tooltip.tool_ptr()).0 == 0 {
                return Err(Error::from_win32());
            }
            Ok(tooltip)
        }
    }

    pub(super) fn show(&mut self, text: &TooltipText, anchor: Bounds<Pixels>, scale: f32) -> Result<()> {
        let physical = |value: Pixels| (f32::from(value) * scale).round() as i32;
        let mut top = POINT { x: physical(anchor.center().x), y: physical(anchor.top()) };
        unsafe { ClientToScreen(self.tool.hwnd, &mut top).ok()? };
        let rect = RECT { left: top.x, top: top.y, right: top.x, bottom: top.y + physical(anchor.size.height) };
        if self.last.as_ref().is_some_and(|(previous, bounds, dpi)| {
            previous == text && *bounds == rect && *dpi == scale
        }) {
            return Ok(());
        }

        let monitor = unsafe { MonitorFromPoint(top, MONITOR_DEFAULTTONEAREST) };
        let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        unsafe { GetMonitorInfoW(monitor, &mut info).ok()? };
        let work = info.rcWork;
        let pad = (6.0 * scale).round() as i32;
        let margin = RECT { left: pad, right: pad, top: pad / 2, bottom: pad / 2 };
        self.message(TTM_SETMARGIN, 0, LPARAM(&margin as *const RECT as isize));
        self.message(TTM_SETMAXTIPWIDTH, 0, LPARAM((420.0 * scale) as isize));
        self.message(TTM_SETTIPBKCOLOR, colorref(text.background).0 as usize, LPARAM(0));
        self.message(TTM_SETTIPTEXTCOLOR, colorref(text.foreground).0 as usize, LPARAM(0));
        let mut utf16: Vec<u16> = text.text.encode_utf16().chain([0]).collect();
        self.tool.lpszText = PWSTR(utf16.as_mut_ptr());
        self.message(TTM_UPDATETIPTEXTW, 0, self.tool_ptr());
        self.text = utf16;

        if self.last.is_none() {
            self.message(TTM_TRACKACTIVATE, 1, self.tool_ptr());
        }
        let mut bubble = RECT::default();
        unsafe { GetWindowRect(self.hwnd, &mut bubble)? };
        let width = bubble.right - bubble.left;
        let height = bubble.bottom - bubble.top;
        let left = (top.x - width / 2).clamp(work.left, (work.right - width).max(work.left));
        let below = rect.bottom + pad;
        let y = if below + height <= work.bottom { below } else { (top.y - pad - height).max(work.top) };
        unsafe {
            SetWindowPos(
                self.hwnd, Some(HWND_TOPMOST), left, y, 0, 0,
                SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER,
            )?;
        }
        self.last = Some((text.clone(), rect, scale));
        Ok(())
    }

    pub(super) fn hide(&mut self) {
        if self.last.take().is_some() {
            self.message(TTM_TRACKACTIVATE, 0, self.tool_ptr());
        }
    }

    fn tool_ptr(&self) -> LPARAM {
        LPARAM(&self.tool as *const TTTOOLINFOW as isize)
    }

    fn message(&self, message: u32, wparam: usize, lparam: LPARAM) -> LRESULT {
        unsafe { SendMessageW(self.hwnd, message, Some(WPARAM(wparam)), Some(lparam)) }
    }
}

impl Drop for NativeTooltip {
    fn drop(&mut self) {
        let _ = unsafe { DestroyWindow(self.hwnd) };
    }
}

fn colorref(color: Rgba) -> COLORREF {
    let channel = |value: f32| (value * 255.0).round() as u32;
    COLORREF(channel(color.r) | channel(color.g) << 8 | channel(color.b) << 16)
}

unsafe extern "system" fn passthrough(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _id: usize,
    _data: usize,
) -> LRESULT {
    match message {
        WM_NCHITTEST => LRESULT(HTTRANSPARENT as isize),
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        _ => unsafe { DefSubclassProc(hwnd, message, wparam, lparam) },
    }
}
