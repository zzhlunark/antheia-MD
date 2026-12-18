#[cfg(target_os = "linux")]
use std::ffi::CString;
use std::ffi::{OsStr, OsString};
use std::fs::{self, DirBuilder, OpenOptions};
use std::io::{self, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::ffi::OsStringExt;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

pub(super) fn trash(path: &Path) -> io::Result<()> {
    let data_home = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|home| Path::new(&home).join(".local/share")))
        .ok_or_else(|| io::Error::other("找不到回收站"))?;
    trash_with_data_home(path, &data_home)
}

fn trash_with_data_home(path: &Path, data_home: &Path) -> io::Result<()> {
    let absolute = std::path::absolute(path)?;
    let name = absolute
        .file_name()
        .ok_or_else(|| io::Error::other("不是文件"))?;
    let parent = absolute
        .parent()
        .ok_or_else(|| io::Error::other("不是文件"))?;
    let source = fs::canonicalize(parent)?.join(name);
    let (mount_start, device) = source_mount(&source)?;
    fs::create_dir_all(data_home)?;
    if fs::metadata(data_home)?.dev() == device {
        return move_into(&source, &data_home.join("Trash"), &source);
    }
    let top = mount_root(&mount_start, device)?;
    trash_on_volume(&source, &top)
}

fn source_mount(source: &Path) -> io::Result<(PathBuf, u64)> {
    let metadata = fs::symlink_metadata(source)?;
    let start = if metadata.file_type().is_dir() {
        source
    } else {
        source
            .parent()
            .ok_or_else(|| io::Error::other("不是文件"))?
    };
    Ok((start.to_path_buf(), fs::metadata(start)?.dev()))
}

fn trash_on_volume(source: &Path, top: &Path) -> io::Result<()> {
    let relative = source.strip_prefix(top).map_err(io::Error::other)?;
    if relative.as_os_str().is_empty() {
        return Err(io::Error::other("无法将挂载点移到回收站"));
    }
    let root = volume_trash(top)?;
    move_into(source, &root, source)
}

fn mount_root(source: &Path, device: u64) -> io::Result<PathBuf> {
    let mut top = source;
    while let Some(parent) = top.parent() {
        if fs::metadata(parent)?.dev() != device {
            break;
        }
        top = parent;
    }
    Ok(top.to_path_buf())
}

fn volume_trash(top: &Path) -> io::Result<PathBuf> {
    // SAFETY: getuid has no arguments or memory requirements.
    let uid = unsafe { libc::getuid() };
    let shared = top.join(".Trash");
    if fs::symlink_metadata(&shared)
        .is_ok_and(|metadata| metadata.is_dir() && metadata.mode() & 0o1000 != 0)
    {
        let root = shared.join(uid.to_string());
        if private_directory(&root).is_ok() {
            return Ok(root);
        }
    }
    let root = top.join(format!(".Trash-{uid}"));
    private_directory(&root)?;
    Ok(root)
}

fn private_directory(path: &Path) -> io::Result<()> {
    match DirBuilder::new().mode(0o700).create(path) {
        Ok(()) => return Ok(()),
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
        Err(error) => return Err(error),
    }
    let metadata = fs::symlink_metadata(path)?;
    // SAFETY: getuid has no arguments or memory requirements.
    if !metadata.is_dir() || metadata.uid() != unsafe { libc::getuid() } {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "回收站目录不可用",
        ));
    }
    fs::set_permissions(path, fs::Permissions::from_mode(0o700))
}

fn move_into(source: &Path, root: &Path, original_path: &Path) -> io::Result<()> {
    private_directory(root)?;
    let files = root.join("files");
    let info = root.join("info");
    private_directory(&files)?;
    private_directory(&info)?;
    let name = source
        .file_name()
        .ok_or_else(|| io::Error::other("不是文件"))?;
    let contents = format!(
        "[Trash Info]\nPath={}\nDeletionDate={}\n",
        encode_path(original_path),
        deletion_date()?
    );
    for number in 0_u64.. {
        let target_name = candidate_name(name, number);
        let target = files.join(&target_name);
        let mut info_name = target_name.clone();
        info_name.push(".trashinfo");
        let info_path = info.join(info_name);
        let mut metadata = match OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&info_path)
        {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error),
        };
        let result = metadata
            .write_all(contents.as_bytes())
            .and_then(|()| rename_unique(source, &target));
        if let Err(error) = result {
            drop(metadata);
            fs::remove_file(&info_path)?;
            if error.kind() == io::ErrorKind::AlreadyExists {
                continue;
            }
            return Err(error);
        }
        return Ok(());
    }
    Err(io::Error::other("回收站名称已用尽"))
}

const NAME_MAX: usize = 255;
const TRASH_INFO_SUFFIX_LEN: usize = ".trashinfo".len();

fn candidate_name(name: &OsStr, number: u64) -> OsString {
    let prefix = if number == 0 {
        Vec::new()
    } else {
        format!("{number}.").into_bytes()
    };
    let max_name_len = NAME_MAX.saturating_sub(TRASH_INFO_SUFFIX_LEN + prefix.len());
    let name_bytes = name.as_bytes();
    let mut length = name_bytes.len().min(max_name_len);
    if let Ok(valid) = std::str::from_utf8(name_bytes) {
        while length > 0 && !valid.is_char_boundary(length) {
            length -= 1;
        }
    }
    let mut candidate = prefix;
    candidate.extend_from_slice(&name_bytes[..length]);
    OsString::from_vec(candidate)
}

#[cfg(target_os = "linux")]
fn rename_unique(source: &Path, target: &Path) -> io::Result<()> {
    let source = CString::new(source.as_os_str().as_bytes())
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidInput, error))?;
    let target = CString::new(target.as_os_str().as_bytes())
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidInput, error))?;
    // SAFETY: both paths are valid NUL-terminated strings for the duration of the call.
    let result = unsafe {
        libc::renameat2(
            libc::AT_FDCWD,
            source.as_ptr(),
            libc::AT_FDCWD,
            target.as_ptr(),
            libc::RENAME_NOREPLACE,
        )
    };
    if result == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

#[cfg(not(target_os = "linux"))]
fn rename_unique(source: &Path, target: &Path) -> io::Result<()> {
    if fs::symlink_metadata(target).is_ok() {
        return Err(io::ErrorKind::AlreadyExists.into());
    }
    fs::rename(source, target)
}

fn encode_path(path: &Path) -> String {
    let mut encoded = String::new();
    for &byte in path.as_os_str().as_bytes() {
        if byte.is_ascii_alphanumeric() || b"/-._~".contains(&byte) {
            encoded.push(char::from(byte));
        } else {
            use std::fmt::Write;
            write!(&mut encoded, "%{byte:02X}").expect("写入 String");
        }
    }
    encoded
}

#[cfg(test)]
fn restore_path(root: &Path, info_path: &Path) -> io::Result<PathBuf> {
    let contents = fs::read_to_string(info_path)?;
    let path = contents
        .lines()
        .find_map(|line| line.strip_prefix("Path="))
        .ok_or_else(|| io::Error::other("回收站信息中没有路径"))?;
    let decoded = decode_path(path)?;
    Ok(if decoded.is_absolute() {
        decoded
    } else {
        root.join(decoded)
    })
}

#[cfg(test)]
fn decode_path(encoded: &str) -> io::Result<PathBuf> {
    use std::os::unix::ffi::OsStringExt;

    let bytes = encoded.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' {
            if index + 2 >= bytes.len() {
                return Err(io::Error::new(io::ErrorKind::InvalidData, "无效的路径编码"));
            }
            let hex = std::str::from_utf8(&bytes[index + 1..index + 3])
                .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
            decoded.push(
                u8::from_str_radix(hex, 16)
                    .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?,
            );
            index += 3;
        } else {
            decoded.push(bytes[index]);
            index += 1;
        }
    }
    Ok(PathBuf::from(OsString::from_vec(decoded)))
}

fn deletion_date() -> io::Result<String> {
    let mut local = std::mem::MaybeUninit::<libc::tm>::uninit();
    // SAFETY: time and localtime_r receive valid pointers. The tm is read only after success.
    let local = unsafe {
        let now = libc::time(std::ptr::null_mut());
        if now == -1 || libc::localtime_r(&now, local.as_mut_ptr()).is_null() {
            return Err(io::Error::last_os_error());
        }
        local.assume_init()
    };
    Ok(format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}",
        local.tm_year + 1900,
        local.tm_mon + 1,
        local.tm_mday,
        local.tm_hour,
        local.tm_min,
        local.tm_sec
    ))
}

#[cfg(test)]
mod tests;
