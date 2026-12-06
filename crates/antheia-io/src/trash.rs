//! 把文件移到回收站（不是直接删掉）。

use std::io;
use std::path::Path;

/// 移到回收站。Windows 走系统回收站，可以在资源管理器里还原；其他系统移到 XDG 回收站目录。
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

#[cfg(not(windows))]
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
