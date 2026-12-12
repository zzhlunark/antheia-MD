//! Windows stable-release download and deferred silent installation.

mod process;

use std::path::PathBuf;

const MAX_PORTABLE: u64 = 64 * 1024 * 1024;
const MAX_INSTALLER: u64 = 32 * 1024 * 1024;

#[derive(Clone, Debug)]
pub(super) struct StagedUpdate {
    pub(super) version: String,
    payload: PathBuf,
    destination: PathBuf,
    installed: bool,
    digest: String,
}

pub(super) fn check_and_stage() -> Result<Option<StagedUpdate>, String> {
    let release = crate::update::latest_release()?;
    if !stable_version(&release.tag_name) {
        return Err("最新 Release 不是稳定版".into());
    }
    if crate::update::newer(&release.tag_name, crate::update::CURRENT_VERSION).is_none() {
        return Ok(None);
    }
    let destination = std::env::current_exe().map_err(|error| error.to_string())?;
    let destination = destination.canonicalize().unwrap_or(destination);
    let Some(destination_dir) = destination.parent() else {
        return Err("程序目录无效".into());
    };
    let installed =
        installed_location()?.is_some_and(|location| same_path(destination_dir, &location));
    let (name, limit) = if installed {
        (installer_asset_name(&release.tag_name), MAX_INSTALLER)
    } else {
        ("antheia-md.exe".into(), MAX_PORTABLE)
    };
    let Some(asset) = release.assets.iter().find(|asset| asset.name == name) else {
        return Err(format!("Release 缺少 {name}"));
    };
    if asset.size == 0 || asset.size > limit {
        return Err("更新文件大小无效".into());
    }
    let digest = asset
        .digest
        .as_deref()
        .and_then(|value| value.strip_prefix("sha256:"))
        .filter(|value| valid_sha256(value))
        .ok_or("Release 没有有效的 SHA-256 摘要")?
        .to_ascii_lowercase();
    let prefix = format!(
        "https://github.com/zzhlunark/antheia-MD/releases/download/{}/",
        release.tag_name
    );
    if !asset.browser_download_url.starts_with(&prefix)
        || !asset.browser_download_url.ends_with(&format!("/{name}"))
    {
        return Err("更新文件地址无效".into());
    }
    if !installed {
        process::check_writable_directory(destination_dir)?;
    }
    let bytes = antheia_media::download(&asset.browser_download_url, limit)?;
    if bytes.len() as u64 != asset.size || sha256(&bytes) != digest {
        return Err("更新文件校验失败".into());
    }
    let directory = crate::session::data_dir().join("updates");
    std::fs::create_dir_all(&directory).map_err(|error| error.to_string())?;
    let extension = if installed { "setup.exe" } else { "exe" };
    let payload = directory.join(format!(
        "update-{}-{}-{}.{}",
        release.tag_name,
        std::process::id(),
        unique_stamp(),
        extension
    ));
    let temporary = payload.with_extension("download");
    std::fs::write(&temporary, bytes).map_err(|error| error.to_string())?;
    if let Err(error) = std::fs::rename(&temporary, &payload) {
        let _ = std::fs::remove_file(&temporary);
        return Err(error.to_string());
    }
    Ok(Some(StagedUpdate {
        version: release.tag_name,
        payload,
        destination,
        installed,
        digest,
    }))
}

pub(super) fn start_after_exit(update: &StagedUpdate) -> Result<(), String> {
    use std::os::windows::process::CommandExt;

    let directory = crate::session::data_dir().join("updates");
    std::fs::create_dir_all(&directory).map_err(|error| error.to_string())?;
    let helper = directory.join(format!(
        "updater-{}-{}.exe",
        std::process::id(),
        unique_stamp()
    ));
    std::fs::copy(
        std::env::current_exe().map_err(|error| error.to_string())?,
        &helper,
    )
    .map_err(|error| error.to_string())?;
    let kind = if update.installed {
        "installed"
    } else {
        "portable"
    };
    let destination = antheia_io::plain_path(&update.destination);
    let args = [
        "--apply-update".to_string(),
        update.payload.to_string_lossy().into_owned(),
        destination.to_string_lossy().into_owned(),
        kind.to_string(),
        update.digest.clone(),
        update.version.clone(),
    ];
    std::process::Command::new(&helper)
        .args(args)
        .creation_flags(0x08000000)
        .spawn()
        .map(|_| ())
        .map_err(|error| {
            let _ = std::fs::remove_file(&helper);
            error.to_string()
        })
}

pub(super) fn apply_helper(args: &[String]) -> Result<(), String> {
    if args.len() != 6 || args[0] != "--apply-update" || !stable_version(&args[5]) {
        return Err("更新参数无效".into());
    }
    let payload = PathBuf::from(&args[1]);
    let destination = PathBuf::from(&args[2]);
    let kind = args[3].as_str();
    let digest = args[4].as_str();
    let bytes = std::fs::read(&payload).map_err(|error| error.to_string())?;
    if sha256(&bytes) != digest || !valid_sha256(digest) {
        return Err("更新文件校验失败".into());
    }
    let Some(_lock) = process::update_lock(&destination)? else {
        let _ = std::fs::remove_file(payload);
        return Ok(());
    };
    process::wait_for_app_instances(&destination)?;
    match kind {
        "installed" => process::run_installer(&payload, &destination)?,
        "portable" => process::replace_portable(&payload, &destination)?,
        _ => return Err("更新类型无效".into()),
    }
    let completed = CompletedUpdate {
        version: args[5].clone(),
        destination,
    };
    let updates = crate::session::data_dir().join("updates");
    std::fs::create_dir_all(&updates).map_err(|error| error.to_string())?;
    let record = serde_json::to_vec(&completed).map_err(|error| error.to_string())?;
    std::fs::write(updates.join("update-complete.json"), record)
        .map_err(|error| error.to_string())?;
    let _ = std::fs::remove_file(payload);
    Ok(())
}

pub(super) fn discard(update: StagedUpdate) {
    let _ = std::fs::remove_file(update.payload);
}

pub(super) fn cleanup_stale_helpers() {
    let directory = crate::session::data_dir().join("updates");
    let Ok(entries) = std::fs::read_dir(directory) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name.starts_with("updater-")
            || (name.starts_with("update-")
                && (name.ends_with(".exe") || name.ends_with(".download")))
        {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

#[derive(serde::Serialize, serde::Deserialize)]
struct CompletedUpdate {
    version: String,
    destination: PathBuf,
}

pub(super) fn take_completed() -> Option<String> {
    let path = crate::session::data_dir().join("updates/update-complete.json");
    let completed: CompletedUpdate = serde_json::from_slice(&std::fs::read(&path).ok()?).ok()?;
    let current = std::env::current_exe().ok()?;
    if !same_path(&current, &completed.destination)
        || crate::update::newer(&completed.version, crate::update::CURRENT_VERSION).is_some()
    {
        return None;
    }
    let _ = std::fs::remove_file(path);
    Some(completed.version.trim_start_matches('v').to_string())
}

pub(super) fn take_failure() -> Option<String> {
    let path = crate::session::data_dir()
        .join("updates")
        .join("update-failure.txt");
    let message = std::fs::read_to_string(&path).ok()?;
    let _ = std::fs::remove_file(path);
    Some(message)
}

fn installed_location() -> Result<Option<PathBuf>, String> {
    use std::os::windows::ffi::OsStringExt;
    use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_MORE_DATA, ERROR_PATH_NOT_FOUND};
    use windows::Win32::System::Registry::{
        HKEY_CURRENT_USER, REG_ROUTINE_FLAGS, RRF_NOEXPAND, RRF_RT_REG_EXPAND_SZ, RRF_RT_REG_SZ,
        RegGetValueW,
    };
    use windows::core::w;

    let key = w!(
        "Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\{0B7F1D2A-6A6C-4E23-BD52-C401B67E8A31}_is1"
    );
    let mut size = 1024u32;
    let bytes = loop {
        if size > 32 * 1024 {
            return Err("注册表安装路径过长".into());
        }
        let mut bytes = vec![0u8; size as usize];
        let result = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                key,
                w!("InstallLocation"),
                REG_ROUTINE_FLAGS(RRF_RT_REG_SZ.0 | RRF_RT_REG_EXPAND_SZ.0 | RRF_NOEXPAND.0),
                None,
                Some(bytes.as_mut_ptr().cast()),
                Some(&mut size),
            )
        };
        if result.0 == 0 {
            bytes.truncate(size as usize);
            break bytes;
        }
        if result == ERROR_FILE_NOT_FOUND || result == ERROR_PATH_NOT_FOUND {
            return Ok(None);
        }
        if result != ERROR_MORE_DATA {
            return Err(format!("读取安装记录失败：{}", result.0));
        }
    };
    let mut wide = bytes
        .chunks_exact(2)
        .map(|pair| u16::from_ne_bytes([pair[0], pair[1]]))
        .take_while(|&unit| unit != 0)
        .collect::<Vec<_>>();
    if wide.contains(&(b'%' as u16)) {
        let mut source = wide;
        source.push(0);
        // SAFETY: source is a NUL-terminated UTF-16 value from the per-user installer registry key.
        let size = unsafe {
            windows::Win32::System::Environment::ExpandEnvironmentStringsW(
                windows::core::PCWSTR(source.as_ptr()),
                None,
            )
        } as usize;
        if size == 0 || size > 32 * 1024 {
            return Err("安装路径中的环境变量无效".into());
        }
        let mut expanded = vec![0u16; size];
        // SAFETY: expanded has the exact output capacity returned by the sizing call.
        let written = unsafe {
            windows::Win32::System::Environment::ExpandEnvironmentStringsW(
                windows::core::PCWSTR(source.as_ptr()),
                Some(&mut expanded),
            )
        } as usize;
        if written == 0 || written > expanded.len() {
            return Err("展开安装路径失败".into());
        }
        expanded.truncate(written.saturating_sub(1));
        wide = expanded;
    }
    Ok(Some(PathBuf::from(std::ffi::OsString::from_wide(&wide))))
}

fn stable_version(version: &str) -> bool {
    let mut parts = version.strip_prefix('v').unwrap_or(version).split('.');
    let is_number = |part: Option<&str>| {
        part.is_some_and(|part| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit()))
    };
    is_number(parts.next())
        && is_number(parts.next())
        && is_number(parts.next())
        && parts.next().is_none()
}

fn same_path(left: &std::path::Path, right: &std::path::Path) -> bool {
    let left = left.canonicalize().unwrap_or_else(|_| left.to_path_buf());
    let right = right.canonicalize().unwrap_or_else(|_| right.to_path_buf());
    left.to_string_lossy()
        .eq_ignore_ascii_case(&right.to_string_lossy())
}

fn valid_sha256(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}

pub(super) fn sha256(bytes: &[u8]) -> String {
    use ring::digest::{SHA256, digest};

    digest(&SHA256, bytes)
        .as_ref()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn installer_asset_name(tag: &str) -> String {
    format!(
        "Antheia-MD-setup-{}.exe",
        tag.strip_prefix('v').unwrap_or(tag)
    )
}

fn unique_stamp() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos()
}

#[cfg(test)]
mod tests {
    use super::{
        CompletedUpdate, installer_asset_name, sha256, stable_version, take_completed, valid_sha256,
    };

    #[test]
    fn installer_asset_name_matches_release_tag_and_asset() {
        assert_eq!(installer_asset_name("v0.2.2"), "Antheia-MD-setup-0.2.2.exe");
        assert_eq!(installer_asset_name("0.2.2"), "Antheia-MD-setup-0.2.2.exe");
    }

    #[test]
    fn only_stable_three_part_release_tags_are_eligible() {
        for version in ["v0.2.2", "0.12.0", "1.2.3"] {
            assert!(stable_version(version), "{version}");
        }
        for version in ["v0.2", "0.2.1-rc1", "nightly", "v0.2.1/evil"] {
            assert!(!stable_version(version), "{version}");
        }
    }

    #[test]
    fn sha256_digest_is_checked_as_hex() {
        let digest = sha256(b"abc");
        assert_eq!(
            digest,
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert!(valid_sha256(&digest));
        assert!(!valid_sha256("sha256:abc"));
    }

    #[test]
    fn latest_stable_release_assets_have_expected_names() {
        assert_eq!(
            installer_asset_name("v1.12.3"),
            "Antheia-MD-setup-1.12.3.exe"
        );
    }

    #[test]
    fn completed_update_is_reported_once_after_startup() {
        let directory = crate::session::data_dir().join("updates");
        std::fs::create_dir_all(&directory).unwrap();
        let path = directory.join("update-complete.json");
        let completed = CompletedUpdate {
            version: format!("v{}", crate::update::CURRENT_VERSION),
            destination: std::env::current_exe().unwrap(),
        };
        std::fs::write(&path, serde_json::to_vec(&completed).unwrap()).unwrap();
        super::cleanup_stale_helpers();
        assert_eq!(
            take_completed().as_deref(),
            Some(crate::update::CURRENT_VERSION)
        );
        assert!(!path.exists());
        assert_eq!(take_completed(), None);
    }
}
