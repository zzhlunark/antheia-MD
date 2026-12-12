use std::path::Path;

pub(super) fn check_writable_directory(directory: &Path) -> Result<(), String> {
    let probe = directory.join(format!(".antheia-update-{}.tmp", unique_stamp()));
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&probe)
        .map_err(|error| format!("程序目录不可写：{error}"))?;
    match std::fs::remove_file(probe) {
        Ok(()) => Ok(()),
        Err(error) => Err(format!("无法清理程序目录检查文件：{error}")),
    }
}

pub(super) fn replace_portable(payload: &Path, destination: &Path) -> Result<(), String> {
    use std::os::windows::ffi::OsStrExt;
    use windows::Win32::Storage::FileSystem::{
        MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH, MoveFileExW,
    };

    let replacement = destination.with_extension(format!("new-{}", std::process::id()));
    std::fs::copy(payload, &replacement).map_err(|error| error.to_string())?;
    let source: Vec<u16> = replacement
        .as_os_str()
        .encode_wide()
        .chain(Some(0))
        .collect();
    let target: Vec<u16> = destination
        .as_os_str()
        .encode_wide()
        .chain(Some(0))
        .collect();
    // SAFETY: both UTF-16 paths are NUL terminated and remain alive for the call.
    if let Err(error) = unsafe {
        MoveFileExW(
            windows::core::PCWSTR(source.as_ptr()),
            windows::core::PCWSTR(target.as_ptr()),
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
        )
    } {
        let _ = std::fs::remove_file(replacement);
        return Err(error.to_string());
    }
    Ok(())
}

pub(super) fn run_installer(payload: &Path, destination: &Path) -> Result<(), String> {
    use std::os::windows::process::CommandExt;

    let directory = destination.parent().ok_or("安装目录无效")?;
    let directory = antheia_io::plain_path(directory);
    let status = std::process::Command::new(payload)
        .args([
            "/VERYSILENT",
            "/SUPPRESSMSGBOXES",
            "/NORESTART",
            "/SP-",
            "/NOCLOSEAPPLICATIONS",
            "/NORESTARTAPPLICATIONS",
        ])
        .raw_arg(format!(r#"/DIR="{}""#, directory.display()))
        .creation_flags(0x08000000)
        .status()
        .map_err(|error| error.to_string())?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("安装程序退出码 {:?}", status.code()))
    }
}

pub(super) fn wait_for_app_instances(destination: &Path) -> Result<(), String> {
    use windows::Win32::{
        Foundation::{CloseHandle, WAIT_OBJECT_0, WAIT_TIMEOUT},
        System::{
            Diagnostics::ToolHelp::{
                CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
                TH32CS_SNAPPROCESS,
            },
            Threading::WaitForSingleObject,
        },
    };

    loop {
        // SAFETY: a process snapshot reads process metadata without opening process memory.
        let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) }
            .map_err(|error| error.to_string())?;
        let mut entry = PROCESSENTRY32W {
            dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut matching = Vec::new();
        // SAFETY: dwSize is initialized as required by Process32FirstW.
        let mut found = match unsafe { Process32FirstW(snapshot, &mut entry) } {
            Ok(()) => true,
            Err(error) => {
                // SAFETY: this function owns the snapshot handle.
                let _ = unsafe { CloseHandle(snapshot) };
                return Err(error.to_string());
            }
        };
        while found {
            if entry.th32ProcessID != 0
                && entry.th32ProcessID != std::process::id()
                && process_name_matches(&entry, destination)
            {
                match open_matching_process(entry.th32ProcessID, destination) {
                    Ok(Some(process)) => matching.push(process),
                    Ok(None) => {}
                    Err(error) => {
                        // SAFETY: this function owns the snapshot handle.
                        let _ = unsafe { CloseHandle(snapshot) };
                        return Err(error);
                    }
                }
            }
            // SAFETY: snapshot and entry remain valid for the call.
            found = unsafe { Process32NextW(snapshot, &mut entry) }.is_ok();
        }
        // SAFETY: this function owns the snapshot handle.
        let _ = unsafe { CloseHandle(snapshot) };
        if matching.is_empty() {
            return Ok(());
        }
        for process in matching {
            // SAFETY: process is open for synchronization and image-path queries.
            let result = unsafe { WaitForSingleObject(process, 500) };
            // SAFETY: this function owns the process handle.
            let _ = unsafe { CloseHandle(process) };
            if result != WAIT_OBJECT_0 && result != WAIT_TIMEOUT {
                return Err("等待应用退出失败".into());
            }
        }
    }
}

fn open_matching_process(
    pid: u32,
    destination: &Path,
) -> Result<Option<windows::Win32::Foundation::HANDLE>, String> {
    use std::os::windows::ffi::OsStringExt;
    use windows::Win32::{
        Foundation::{CloseHandle, ERROR_INVALID_PARAMETER},
        System::Threading::{
            OpenProcess, PROCESS_NAME_FORMAT, PROCESS_QUERY_LIMITED_INFORMATION,
            PROCESS_SYNCHRONIZE, QueryFullProcessImageNameW,
        },
    };

    // SAFETY: only query the executable path and wait for process termination.
    let process = match unsafe {
        OpenProcess(
            PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE,
            false,
            pid,
        )
    } {
        Ok(process) => process,
        Err(error) if error.code() == ERROR_INVALID_PARAMETER.to_hresult() => {
            return Ok(None);
        }
        Err(error) => return Err(error.to_string()),
    };
    let mut path = vec![0u16; 32_768];
    let mut length = path.len() as u32;
    // SAFETY: path is writable and length is its allocated UTF-16 capacity.
    let queried = unsafe {
        QueryFullProcessImageNameW(
            process,
            PROCESS_NAME_FORMAT(0),
            windows::core::PWSTR(path.as_mut_ptr()),
            &mut length,
        )
    };
    if queried.is_err() {
        // SAFETY: a signaled process handle confirms the matching process already exited.
        let exited = unsafe { windows::Win32::System::Threading::WaitForSingleObject(process, 0) }
            == windows::Win32::Foundation::WAIT_OBJECT_0;
        // SAFETY: this function owns the process handle.
        let _ = unsafe { CloseHandle(process) };
        if exited {
            return Ok(None);
        }
        return Err("无法读取 Antheia-MD 进程路径".into());
    }
    path.truncate(length as usize);
    let process_path = std::path::PathBuf::from(std::ffi::OsString::from_wide(&path));
    if same_path(&process_path, destination) {
        Ok(Some(process))
    } else {
        // SAFETY: this function owns the process handle.
        let _ = unsafe { CloseHandle(process) };
        Ok(None)
    }
}

fn process_name_matches(
    entry: &windows::Win32::System::Diagnostics::ToolHelp::PROCESSENTRY32W,
    destination: &Path,
) -> bool {
    use std::os::windows::ffi::OsStringExt;

    let Some(name) = destination.file_name() else {
        return false;
    };
    let length = entry
        .szExeFile
        .iter()
        .position(|&unit| unit == 0)
        .unwrap_or(entry.szExeFile.len());
    let process_name = std::ffi::OsString::from_wide(&entry.szExeFile[..length]);
    name.to_string_lossy()
        .eq_ignore_ascii_case(&process_name.to_string_lossy())
}

pub(super) fn update_lock(destination: &Path) -> Result<Option<UpdateLock>, String> {
    use windows::Win32::{
        Foundation::{
            CloseHandle, ERROR_ALREADY_EXISTS, ERROR_SUCCESS, GetLastError, SetLastError,
        },
        System::Threading::CreateMutexW,
    };

    let canonical = destination
        .canonicalize()
        .unwrap_or_else(|_| destination.to_path_buf());
    let key =
        crate::auto_update::sha256(canonical.to_string_lossy().to_ascii_lowercase().as_bytes());
    let name: Vec<u16> = format!("Local\\Antheia-MD-update-{}", &key[..16])
        .encode_utf16()
        .chain(Some(0))
        .collect();
    // SAFETY: resetting the thread-local error code lets this function distinguish a new mutex.
    unsafe { SetLastError(ERROR_SUCCESS) };
    let mutex = unsafe { CreateMutexW(None, true, windows::core::PCWSTR(name.as_ptr())) }
        .map_err(|error| error.to_string())?;
    // SAFETY: GetLastError reads the status from the immediately preceding CreateMutexW call.
    if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
        // SAFETY: this function owns the mutex handle.
        let _ = unsafe { CloseHandle(mutex) };
        return Ok(None);
    }
    Ok(Some(UpdateLock(mutex)))
}

pub(super) struct UpdateLock(windows::Win32::Foundation::HANDLE);

impl Drop for UpdateLock {
    fn drop(&mut self) {
        // SAFETY: this guard owns the mutex handle.
        let _ = unsafe { windows::Win32::Foundation::CloseHandle(self.0) };
    }
}

fn same_path(left: &Path, right: &Path) -> bool {
    let left = left.canonicalize().unwrap_or_else(|_| left.to_path_buf());
    let right = right.canonicalize().unwrap_or_else(|_| right.to_path_buf());
    left.to_string_lossy()
        .eq_ignore_ascii_case(&right.to_string_lossy())
}

fn unique_stamp() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos()
}
