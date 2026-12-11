//! Windows 11 的贴靠布局：鼠标停在最大化按钮上时系统弹出布局选择。
//!
//! 系统只认非客户区的最大化按钮（`WM_NCHITTEST` 返回 `HTMAXBUTTON`）。标题栏是我们自己画的，
//! 所以给窗口挂一个子类过程：落在我们画的最大化按钮上时报告 `HTMAXBUTTON`。这块区域的鼠标
//! 消息从此走非客户区，悬停与点击也由这里处理，界面按 [`hot`] 画悬停底色。

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::ScreenToClient;
use windows::core::BOOL;
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumThreadWindows, HTCLIENT, HTMAXBUTTON, IsWindowVisible, IsZoomed, SW_MAXIMIZE, SW_RESTORE, ShowWindow, WM_MOUSEMOVE, WM_NCHITTEST,
    WM_NCLBUTTONDBLCLK, WM_NCLBUTTONDOWN, WM_NCLBUTTONUP, WM_NCMOUSELEAVE, WM_NCMOUSEMOVE,
};

/// 已挂上子类的窗口。
static HWND_: AtomicIsize = AtomicIsize::new(0);
/// 最大化按钮在客户区里的位置（逻辑像素，左、上、右、下）。
static BUTTON: Mutex<(f32, f32, f32, f32)> = Mutex::new((0.0, 0.0, 0.0, 0.0));
static HOT: AtomicBool = AtomicBool::new(false);
static PRESSED: AtomicBool = AtomicBool::new(false);
/// 悬停变化时叫醒界面重画。
static WAKER: Mutex<Option<cpui::Waker>> = Mutex::new(None);

/// 指针是否停在最大化按钮上。
pub fn hot() -> bool {
    HOT.load(Ordering::Relaxed)
}

/// 每帧报一次最大化按钮的位置（客户区逻辑像素）；第一次调用时给窗口挂上子类。
pub fn set_max_button(rect: (f32, f32, f32, f32), waker: Option<cpui::Waker>) {
    *BUTTON.lock().unwrap() = rect;
    if HWND_.load(Ordering::Relaxed) != 0 {
        return;
    }
    *WAKER.lock().unwrap() = waker;
    unsafe {
        let mut found = HWND::default();
        let _ = EnumThreadWindows(GetCurrentThreadId(), Some(pick), LPARAM(&mut found as *mut HWND as isize));
        if found == HWND::default() {
            return;
        }
        if SetWindowSubclass(found, Some(proc_), 0x5A57, 0).as_bool() {
            HWND_.store(found.0 as isize, Ordering::Relaxed);
        }
    }
}

unsafe extern "system" fn pick(hwnd: HWND, out: LPARAM) -> BOOL {
    unsafe {
        if IsWindowVisible(hwnd).as_bool() {
            *(out.0 as *mut HWND) = hwnd;
            return BOOL(0);
        }
    }
    BOOL(1)
}

fn set_hot(on: bool) {
    if HOT.swap(on, Ordering::Relaxed) != on
        && let Some(w) = WAKER.lock().unwrap().as_ref()
    {
        w.wake();
    }
}

/// 屏幕坐标的点是否落在最大化按钮上。
unsafe fn over_button(hwnd: HWND, lparam: LPARAM) -> bool {
    let (x, y) = ((lparam.0 & 0xffff) as i16 as i32, ((lparam.0 >> 16) & 0xffff) as i16 as i32);
    let mut p = POINT { x, y };
    unsafe {
        if !ScreenToClient(hwnd, &mut p).as_bool() {
            return false;
        }
        let scale = GetDpiForWindow(hwnd).max(96) as f32 / 96.0;
        let (l, t, r, b) = *BUTTON.lock().unwrap();
        let r = RECT { left: (l * scale) as i32, top: (t * scale) as i32, right: (r * scale) as i32, bottom: (b * scale) as i32 };
        p.x >= r.left && p.x < r.right && p.y >= r.top && p.y < r.bottom
    }
}

unsafe extern "system" fn proc_(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM, _id: usize, _data: usize) -> LRESULT {
    unsafe {
        let is_max = wparam.0 == HTMAXBUTTON as usize;
        match msg {
            WM_NCHITTEST => {
                let hit = DefSubclassProc(hwnd, msg, wparam, lparam);
                if hit.0 == HTCLIENT as isize && over_button(hwnd, lparam) {
                    return LRESULT(HTMAXBUTTON as isize);
                }
                return hit;
            }
            WM_NCMOUSEMOVE => set_hot(is_max),
            WM_NCMOUSELEAVE | WM_MOUSEMOVE => {
                set_hot(false);
                PRESSED.store(false, Ordering::Relaxed);
            }
            WM_NCLBUTTONDOWN | WM_NCLBUTTONDBLCLK if is_max => {
                PRESSED.store(true, Ordering::Relaxed);
                return LRESULT(0);
            }
            WM_NCLBUTTONUP if is_max => {
                if PRESSED.swap(false, Ordering::Relaxed) {
                    let _ = ShowWindow(hwnd, if IsZoomed(hwnd).as_bool() { SW_RESTORE } else { SW_MAXIMIZE });
                }
                return LRESULT(0);
            }
            _ => {}
        }
        DefSubclassProc(hwnd, msg, wparam, lparam)
    }
}
