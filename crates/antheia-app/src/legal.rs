//! 离线查看项目及其依赖的许可证。

use std::path::{Path, PathBuf};

const LICENSE: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/LICENSE.html.gz"));
const NOTICES: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/THIRD-PARTY-NOTICES.html.gz"));

pub fn open_license() {
    open_document("LICENSE.html", LICENSE, None);
}

pub fn open_third_party_notices() {
    let bundled = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().and_then(find_notice_file));
    open_document("THIRD-PARTY-NOTICES.html", NOTICES, bundled);
}

fn open_document(name: &str, compressed: &[u8], bundled: Option<PathBuf>) {
    let path = match bundled {
        Some(path) => path,
        None => match extract_document(name, compressed) {
            Ok(path) => path,
            Err(error) => {
                eprintln!("准备许可证文件失败：{error}");
                return;
            }
        },
    };
    crate::platform::open_url(&path.to_string_lossy());
}

fn find_notice_file(directory: &Path) -> Option<PathBuf> {
    let beside = directory.join("THIRD-PARTY-NOTICES.html");
    if beside.is_file() {
        return Some(beside);
    }
    #[cfg(target_os = "macos")]
    {
        let resources = directory.parent()?.join("Resources");
        let bundled = resources.join("THIRD-PARTY-NOTICES.html");
        if bundled.is_file() {
            return Some(bundled);
        }
    }
    None
}

fn extract_document(name: &str, compressed: &[u8]) -> std::io::Result<PathBuf> {
    write_document(&crate::session::data_dir().join("legal"), name, compressed)
}

fn write_document(directory: &Path, name: &str, compressed: &[u8]) -> std::io::Result<PathBuf> {
    let path = directory.join(name);
    let contents = decompress(compressed);
    if std::fs::read(&path).ok().as_deref() != Some(contents.as_slice()) {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        antheia_io::write_bytes_atomic_buffered(&path, &contents)?;
    }
    Ok(path)
}

fn decompress(compressed: &[u8]) -> Vec<u8> {
    use std::io::Read as _;

    let mut contents = Vec::new();
    flate2::read::GzDecoder::new(compressed)
        .read_to_end(&mut contents)
        .expect("内嵌许可证文件损坏");
    contents
}

#[cfg(test)]
mod tests {
    use super::{decompress, find_notice_file};

    #[test]
    fn embedded_documents_contain_full_project_and_asset_licenses() {
        let license = decompress(super::LICENSE);
        let license = String::from_utf8(license).unwrap();
        assert!(license.contains("Apache License, Version 2.0"));

        let notices = decompress(super::NOTICES);
        let notices = String::from_utf8(notices).unwrap();
        for expected in [
            "Third-party notices",
            "Lucide Contributors",
            "GitHub, Inc.",
            "Great Vibes",
            "Apache License, Version 2.0",
            "CPUI",
            "Winc NOTICE",
        ] {
            assert!(notices.contains(expected), "缺少许可证内容：{expected}");
        }
    }

    #[test]
    fn bundled_notices_are_preferred_when_available() {
        let directory = std::env::temp_dir().join(format!("antheia-legal-{}", std::process::id()));
        std::fs::create_dir_all(&directory).unwrap();
        let expected = directory.join("THIRD-PARTY-NOTICES.html");
        std::fs::write(&expected, "notices").unwrap();
        assert_eq!(find_notice_file(&directory), Some(expected));
        let _ = std::fs::remove_dir_all(directory);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn bundled_notices_are_found_in_macos_app_resources() {
        let directory = std::env::temp_dir().join(format!(
            "antheia-legal-app-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let executable = directory.join("Antheia-MD.app/Contents/MacOS");
        let resources = directory.join("Antheia-MD.app/Contents/Resources");
        std::fs::create_dir_all(&executable).unwrap();
        std::fs::create_dir_all(&resources).unwrap();
        let expected = resources.join("THIRD-PARTY-NOTICES.html");
        std::fs::write(&expected, "notices").unwrap();

        assert_eq!(find_notice_file(&executable), Some(expected));

        let _ = std::fs::remove_dir_all(directory);
    }

    #[test]
    fn embedded_notices_can_be_extracted_for_single_file_builds() {
        let directory = std::env::temp_dir().join(format!(
            "antheia-legal-extract-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let path = super::write_document(&directory, "test-notices.html", super::NOTICES).unwrap();
        assert_eq!(std::fs::read(path).unwrap(), decompress(super::NOTICES));
        let _ = std::fs::remove_dir_all(directory);
    }
}
