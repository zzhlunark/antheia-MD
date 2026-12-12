//! 把文件移到回收站（不是直接删掉）。

use std::io;
use std::path::Path;

/// 移到系统回收站。macOS 使用 Finder 废纸篓，其余 Unix 使用 XDG 目录。
pub fn trash(path: &Path) -> io::Result<()> {
    imp(path)
}

#[cfg(windows)]
fn imp(path: &Path) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows::Win32::UI::Shell::{FO_DELETE, FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_NOERRORUI, FOF_SILENT, SHFILEOPSTRUCTW, SHFileOperationW};
    // pFrom 是以两个 0 结尾的列表。
    let mut from: Vec<u16> = crate::plain_path(path).as_os_str().encode_wide().collect();
    from.extend([0, 0]);
    let mut op = SHFILEOPSTRUCTW {
        wFunc: FO_DELETE,
        pFrom: windows::core::PCWSTR(from.as_ptr()),
        fFlags: (FOF_ALLOWUNDO.0 | FOF_NOCONFIRMATION.0 | FOF_NOERRORUI.0 | FOF_SILENT.0) as u16,
        ..Default::default()
    };
    let code = unsafe { SHFileOperationW(&mut op) };
    if code != 0 || op.fAnyOperationsAborted.as_bool() {
        return Err(io::Error::other(format!("无法移到回收站（{code}）")));
    }
    Ok(())
}

#[cfg(target_os = "macos")]
fn imp(path: &Path) -> io::Result<()> {
    use std::ffi::{CStr, CString};
    use std::os::unix::ffi::OsStrExt;

    use objc2::rc::autoreleasepool;
    use objc2::runtime::{AnyObject, Bool};
    use objc2::{class, msg_send};

    #[link(name = "Foundation", kind = "framework")]
    unsafe extern "C" {}

    let absolute = std::path::absolute(path)?;
    let is_directory = std::fs::symlink_metadata(&absolute)?.is_dir();
    let bytes = CString::new(absolute.as_os_str().as_bytes())
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidInput, error))?;
    autoreleasepool(|_| {
        // SAFETY: Foundation objects stay alive in this pool. The path is NUL-terminated,
        // NSError is an out parameter, and no object pointer escapes this call.
        unsafe {
            let url: *mut AnyObject = msg_send![class!(NSURL),
                fileURLWithFileSystemRepresentation: bytes.as_ptr(),
                isDirectory: Bool::new(is_directory),
                relativeToURL: std::ptr::null::<AnyObject>()
            ];
            if url.is_null() {
                return Err(io::Error::other("无法创建文件 URL"));
            }
            let manager: *mut AnyObject = msg_send![class!(NSFileManager), defaultManager];
            let mut error: *mut AnyObject = std::ptr::null_mut();
            let moved: Bool = msg_send![manager,
                trashItemAtURL: url,
                resultingItemURL: std::ptr::null_mut::<*mut AnyObject>(),
                error: &mut error
            ];
            if moved.as_bool() {
                return Ok(());
            }
            let description: *mut AnyObject = if error.is_null() {
                std::ptr::null_mut()
            } else {
                msg_send![error, localizedDescription]
            };
            let message: *const std::ffi::c_char = if description.is_null() {
                std::ptr::null()
            } else {
                msg_send![description, UTF8String]
            };
            let message = if message.is_null() {
                "无法移到废纸篓".to_string()
            } else {
                CStr::from_ptr(message).to_string_lossy().into_owned()
            };
            Err(io::Error::other(message))
        }
    })
}

#[cfg(all(not(windows), not(target_os = "macos")))]
fn imp(path: &Path) -> io::Result<()> {
    let home = std::env::var_os("XDG_DATA_HOME")
        .map(std::path::PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| Path::new(&h).join(".local/share")))
        .ok_or_else(|| io::Error::other("找不到回收站"))?;
    let (files, info) = (home.join("Trash/files"), home.join("Trash/info"));
    std::fs::create_dir_all(&files)?;
    std::fs::create_dir_all(&info)?;
    let name = path.file_name().ok_or_else(|| io::Error::other("不是文件"))?.to_string_lossy().into_owned();
    let mut target = name.clone();
    let mut n = 1;
    while files.join(&target).exists() {
        n += 1;
        target = format!("{n}.{name}");
    }
    let abs = std::fs::canonicalize(path)?;
    std::fs::write(info.join(format!("{target}.trashinfo")), format!("[Trash Info]\nPath={}\nDeletionDate=1970-01-01T00:00:00\n", abs.display()))?;
    std::fs::rename(path, files.join(&target))
}
