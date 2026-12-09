//! 目录列举、原子写往返、编码保存往返与重命名失败时保留原文件。

use super::*;

#[test]
fn list_markdown_files_on_a_temp_dir() {
    let dir = std::env::temp_dir().join("antheia-io-test");
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("b.md"), "# b").unwrap();
    fs::write(dir.join("a.md"), "# a").unwrap();
    fs::write(dir.join("c.txt"), "nope").unwrap();
    fs::create_dir_all(dir.join("sub")).unwrap();
    fs::write(dir.join("sub/d.md"), "# d").unwrap();

    let files = list_markdown_files(&dir);
    let names: Vec<_> = files.iter().filter_map(|p| p.file_name()).collect();
    assert_eq!(names.len(), 2, "got {:?}", names);
    // 按名字排序，文件树才有稳定顺序
    assert!(files[0].ends_with("a.md"));
    assert!(files[1].ends_with("b.md"));
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn list_on_a_missing_dir_is_empty_not_a_panic() {
    assert!(list_markdown_files(Path::new("/definitely/not/here")).is_empty());
}

#[test]
fn write_atomic_roundtrips() {
    let dir = std::env::temp_dir().join("antheia-io-write-test");
    let _ = fs::remove_dir_all(&dir);
    let p = dir.join("note.md");
    write_atomic(&p, "# 标题\n\n内容").unwrap();
    assert_eq!(read_text(&p).unwrap().0, "# 标题\n\n内容");
    // 覆盖写也要成功（Windows 上 rename 到已存在文件会失败）
    write_atomic(&p, "改了").unwrap();
    assert_eq!(read_text(&p).unwrap().0, "改了");
    // 不该留下临时文件
    let leftovers: Vec<_> = fs::read_dir(&dir)
        .unwrap()
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().contains("antheia-tmp"))
        .collect();
    assert!(leftovers.is_empty(), "临时文件没清掉");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn saved_encoding_roundtrips_with_bom_and_unicode() {
    let dir = std::env::temp_dir().join(format!("antheia-encoding-{}", std::process::id()));
    let path = dir.join("note.md");
    for enc in [
        Encoding::Utf8,
        Encoding::Utf8Bom,
        Encoding::Utf16Le,
        Encoding::Utf16Be,
        Encoding::Gb18030,
    ] {
        // 混合行尾（第一行 LF、第二行 CRLF）也按 CRLF 文件处理，
        // 读回归一化为 LF，行尾另报。
        write_atomic_encoded(&path, "# 中文\n正文 😀\r\n", enc).unwrap();
        let (text, got_enc, eol) = read_text(&path).unwrap();
        assert_eq!(got_enc, enc);
        assert_eq!(eol, Eol::Crlf);
        assert_eq!(text, "# 中文\n正文 😀\n");
    }
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn conditional_atomic_save_preserves_external_changes_and_reports_current_version() {
    let dir = std::env::temp_dir().join(format!("antheia-conditional-save-{}", std::process::id()));
    let path = dir.join("note.md");
    let _ = fs::remove_dir_all(&dir);
    write_atomic_encoded(&path, "base\r\n", Encoding::Utf8Bom).unwrap();
    write_atomic_encoded_if_unchanged(&path, "edited\r\n", Encoding::Utf8Bom, "base\n", Eol::Crlf)
        .unwrap();
    assert_eq!(
        read_text(&path).unwrap(),
        ("edited\n".into(), Encoding::Utf8Bom, Eol::Crlf)
    );

    write_atomic(&path, "external\n").unwrap();
    let error = write_atomic_encoded_if_unchanged(
        &path,
        "should not overwrite\n",
        Encoding::Utf8Bom,
        "edited\n",
        Eol::Crlf,
    )
    .unwrap_err();
    match error {
        AtomicWriteError::Conflict {
            actual: Some(actual),
        } => {
            assert_eq!(actual.text, "external\n");
            assert_eq!(actual.encoding, Encoding::Utf8);
            assert_eq!(actual.eol, Eol::Lf);
        }
        error => panic!("expected external-edit conflict, got {error:?}"),
    }
    assert_eq!(read_text(&path).unwrap().0, "external\n");
    assert_eq!(
        fs::read_dir(&dir).unwrap().count(),
        1,
        "temporary files are cleaned after conflict"
    );
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn conditional_atomic_save_reports_a_deleted_file_without_recreating_it() {
    let dir = std::env::temp_dir().join(format!("antheia-deleted-save-{}", std::process::id()));
    let path = dir.join("note.md");
    let _ = fs::remove_dir_all(&dir);
    write_atomic(&path, "base\n").unwrap();
    fs::remove_file(&path).unwrap();

    let error =
        write_atomic_encoded_if_unchanged(&path, "edited\n", Encoding::Utf8, "base\n", Eol::Lf)
            .unwrap_err();
    assert!(matches!(error, AtomicWriteError::Conflict { actual: None }));
    assert!(!path.exists());
    assert_eq!(fs::read_dir(&dir).unwrap().count(), 0);
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn conditional_atomic_save_detects_encoding_and_line_ending_changes() {
    let dir = std::env::temp_dir().join(format!(
        "antheia-save-format-conflict-{}",
        std::process::id()
    ));
    let path = dir.join("note.md");
    let _ = fs::remove_dir_all(&dir);

    write_atomic_encoded(&path, "base\n", Encoding::Utf8).unwrap();
    write_atomic_encoded(&path, "base\r\n", Encoding::Utf8).unwrap();
    let error = write_atomic_encoded_if_unchanged(
        &path,
        "edited\n",
        Encoding::Utf8,
        "base\n",
        Eol::Lf,
    )
    .unwrap_err();
    assert!(matches!(
        error,
        AtomicWriteError::Conflict {
            actual: Some(DiskVersion { eol: Eol::Crlf, .. })
        }
    ));

    write_atomic_encoded(&path, "base\n", Encoding::Utf8Bom).unwrap();
    let error = write_atomic_encoded_if_unchanged(
        &path,
        "edited\n",
        Encoding::Utf8,
        "base\n",
        Eol::Lf,
    )
    .unwrap_err();
    assert!(matches!(
        error,
        AtomicWriteError::Conflict {
            actual: Some(DiskVersion {
                encoding: Encoding::Utf8Bom,
                ..
            })
        }
    ));
    assert_eq!(read_text(&path).unwrap().1, Encoding::Utf8Bom);
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn conditional_atomic_save_detects_change_after_temp_file_is_synced() {
    let dir = std::env::temp_dir().join(format!(
        "antheia-racing-save-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    let path = dir.join("note.md");
    let _ = fs::remove_dir_all(&dir);
    write_atomic(&path, "base\n").unwrap();

    let result = super::super::write::write_bytes_atomic_checked(
        &path,
        b"edited\n",
        "base\n",
        Encoding::Utf8,
        Eol::Lf,
        || write_atomic(&path, "external\n").unwrap(),
    );

    assert!(matches!(
        result,
        Err(AtomicWriteError::Conflict {
            actual: Some(DiskVersion { ref text, .. })
        }) if text == "external\n"
    ));
    assert_eq!(read_text(&path).unwrap().0, "external\n");
    assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
    fs::remove_dir_all(dir).unwrap();
}

#[cfg(windows)]
#[test]
fn case_only_rename_is_not_mistaken_for_an_existing_target() {
    let dir = std::env::temp_dir().join(format!(
        "antheia-case-rename-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let from = dir.join("Note.md");
    let to = dir.join("NOTE.md");
    fs::write(&from, "content").unwrap();

    rename_file(&from, &to).unwrap();

    assert_eq!(fs::read_to_string(&to).unwrap(), "content");
    let names: Vec<_> = fs::read_dir(&dir)
        .unwrap()
        .flatten()
        .map(|entry| entry.file_name())
        .collect();
    assert_eq!(names, [std::ffi::OsString::from("NOTE.md")]);
    fs::remove_dir_all(dir).unwrap();
}

#[cfg(windows)]
#[test]
fn failed_rename_preserves_original_file_and_cleans_temporary_file() {
    use std::os::windows::fs::OpenOptionsExt;
    let dir = std::env::temp_dir().join(format!("antheia-locked-save-{}", std::process::id()));
    let path = dir.join("note.md");
    write_atomic(&path, "original").unwrap();
    // 禁止共享删除，稳定模拟 rename 遭其他程序占用的情况。
    let locked = fs::OpenOptions::new()
        .read(true)
        .share_mode(1)
        .open(&path)
        .unwrap();
    assert!(write_atomic(&path, "replacement").is_err());
    assert_eq!(fs::read_to_string(&path).unwrap(), "original");
    assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
    drop(locked);
    fs::remove_dir_all(dir).unwrap();
}
