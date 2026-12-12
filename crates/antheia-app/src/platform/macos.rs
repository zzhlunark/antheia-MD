//! macOS 的应用数据目录、富文本剪贴板和本地时区。

use std::ffi::{CStr, c_char};
use std::path::PathBuf;

use objc2::rc::autoreleasepool;
use objc2::runtime::AnyObject;
use objc2::{class, msg_send};

#[link(name = "AppKit", kind = "framework")]
// SAFETY: AppKit 导出的全局 NSString 常量，进程运行期间一直有效。
unsafe extern "C" {
    static NSPasteboardTypeHTML: &'static AnyObject;
}

pub(crate) fn data_dir() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
        .join("Library/Application Support/Antheia-MD")
}

/// 在主线程读取 `public.html`，在自动释放池结束前复制 NSString。
pub(crate) fn clipboard_html() -> Option<String> {
    autoreleasepool(|_| {
        // SAFETY: 粘贴动作在主线程执行。返回对象与 UTF-8 指针均检查为空，
        // 字符串在自动释放池结束前复制到 Rust 所有的内存。
        unsafe {
            let board: *mut AnyObject = msg_send![class!(NSPasteboard), generalPasteboard];
            let board = board.as_ref()?;
            let html: *mut AnyObject = msg_send![board, stringForType: NSPasteboardTypeHTML];
            let html = html.as_ref()?;
            let utf8: *const c_char = msg_send![html, UTF8String];
            if utf8.is_null() {
                return None;
            }
            Some(CStr::from_ptr(utf8).to_string_lossy().into_owned())
        }
    })
}

pub(crate) fn offset_secs(seconds: i64) -> i64 {
    let timestamp = seconds as libc::time_t;
    let mut local = std::mem::MaybeUninit::<libc::tm>::uninit();
    // SAFETY: 两个指针都指向有效局部变量，localtime_r 只写入 local，且可并发调用。
    if unsafe { libc::localtime_r(&timestamp, local.as_mut_ptr()) }.is_null() {
        return 0;
    }
    // SAFETY: localtime_r 返回非空时，已初始化整个 tm。
    unsafe { local.assume_init() }.tm_gmtoff as i64
}
