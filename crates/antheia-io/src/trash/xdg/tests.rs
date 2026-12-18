use super::*;
use std::os::unix::ffi::OsStrExt;

fn temporary_directory() -> PathBuf {
    let path = std::env::temp_dir().join(format!(
        "antheia-trash-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir(&path).unwrap();
    path
}

#[test]
fn trash_writes_encoded_path_and_current_local_date() {
    let temp = temporary_directory();
    let source_dir = temp.join("source");
    fs::create_dir(&source_dir).unwrap();
    let source = source_dir.join("hello % world\n.md");
    fs::write(&source, "content").unwrap();

    move_into(&source, &temp.join("Trash"), &source).unwrap();

    assert_eq!(
        fs::read(temp.join("Trash/files/hello % world\n.md")).unwrap(),
        b"content"
    );
    let info_path = temp.join("Trash/info/hello % world\n.md.trashinfo");
    let info = fs::read_to_string(&info_path).unwrap();
    assert!(info.contains("/hello%20%25%20world%0A.md\n"));
    assert!(info.contains(&format!(
        "DeletionDate={}T",
        &deletion_date().unwrap()[..10]
    )));
    assert!(!info.contains("1970-01-01"));
    assert_eq!(
        restore_path(Path::new("/mount"), &info_path).unwrap(),
        source
    );

    fs::remove_dir_all(temp).unwrap();
}

#[test]
fn trash_allocates_distinct_names_for_repeated_files() {
    let temp = temporary_directory();
    let root = temp.join("Trash");
    let source_dir = temp.join("source");
    fs::create_dir(&source_dir).unwrap();
    fs::write(source_dir.join("note.md"), "first").unwrap();
    move_into(&source_dir.join("note.md"), &root, Path::new("/note.md")).unwrap();
    fs::write(source_dir.join("note.md"), "second").unwrap();
    move_into(&source_dir.join("note.md"), &root, Path::new("/note.md")).unwrap();

    assert_eq!(fs::read(root.join("files/note.md")).unwrap(), b"first");
    assert_eq!(fs::read(root.join("files/1.note.md")).unwrap(), b"second");
    assert!(root.join("info/1.note.md.trashinfo").exists());

    fs::remove_dir_all(temp).unwrap();
}

#[test]
fn source_mount_uses_the_parent_device_for_a_regular_file() {
    let temp = temporary_directory();
    let source = temp.join("note.md");
    fs::write(&source, "content").unwrap();

    let (start, device) = source_mount(&source).unwrap();

    assert_eq!(start, temp);
    assert_eq!(device, fs::metadata(&temp).unwrap().dev());

    fs::remove_dir_all(temp).unwrap();
}

#[test]
fn long_names_leave_room_for_the_trashinfo_suffix() {
    let temp = temporary_directory();
    let source_dir = temp.join("source");
    fs::create_dir(&source_dir).unwrap();
    let source = source_dir.join("a".repeat(247));
    fs::write(&source, "content").unwrap();

    move_into(&source, &temp.join("Trash"), &source).unwrap();

    let stored_name = fs::read_dir(temp.join("Trash/files"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .file_name();
    let stored_bytes = stored_name.as_os_str().as_bytes();
    assert_eq!(stored_bytes.len(), 245);
    assert!(
        temp.join("Trash/info")
            .join(format!("{}.trashinfo", stored_name.to_string_lossy()))
            .exists()
    );
    assert!(!source.exists());

    fs::remove_dir_all(temp).unwrap();
}

#[test]
fn candidate_name_preserves_invalid_utf8_without_exceeding_name_max() {
    let mut bytes = [b'x'; 247];
    bytes[0] = 0xFF;
    let name = OsStr::from_bytes(&bytes);
    let candidate = candidate_name(name, 0);

    assert_eq!(candidate.as_bytes(), &bytes[..245]);
    assert!(candidate.to_str().is_none());
}

#[test]
fn trash_moves_a_symlink_without_resolving_its_target() {
    use std::os::unix::fs::symlink;

    let temp = temporary_directory();
    let root = temp.join("Trash");
    let source_dir = temp.join("source");
    fs::create_dir(&source_dir).unwrap();
    fs::write(source_dir.join("target"), "keep").unwrap();
    symlink("target", source_dir.join("link")).unwrap();
    move_into(&source_dir.join("link"), &root, Path::new("/source/link")).unwrap();

    assert!(source_dir.join("target").exists());
    assert!(
        fs::symlink_metadata(root.join("files/link"))
            .unwrap()
            .file_type()
            .is_symlink()
    );

    fs::remove_dir_all(temp).unwrap();
}

#[cfg(target_os = "linux")]
#[test]
fn cross_device_move_through_a_symlinked_parent_uses_the_volume_trash() {
    use std::os::unix::fs::symlink;

    let Some(shm) = Path::new("/dev/shm").canonicalize().ok() else {
        return;
    };
    let data_home = std::env::temp_dir().join(format!(
        "antheia-trash-data-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let name = format!(
        "antheia-trash-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    );
    let source_dir = shm.join(format!("{name}-dir"));
    let source = source_dir.join(&name);
    let uid = unsafe { libc::getuid() };
    let shared = shm.join(".Trash");
    let root = if fs::symlink_metadata(&shared)
        .is_ok_and(|metadata| metadata.is_dir() && metadata.mode() & 0o1000 != 0)
    {
        shared.join(uid.to_string())
    } else {
        shm.join(format!(".Trash-{uid}"))
    };
    let root_existed = fs::symlink_metadata(&root).is_ok();
    fs::create_dir(&data_home).unwrap();
    if fs::metadata(&shm).unwrap().dev() == fs::metadata(&data_home).unwrap().dev() {
        fs::remove_dir(data_home).unwrap();
        return;
    }
    fs::create_dir(&source_dir).unwrap();
    fs::write(&source, "content").unwrap();
    let linked_parent = data_home.join("notes");
    symlink(&source_dir, &linked_parent).unwrap();
    let result = trash_with_data_home(&linked_parent.join(&name), &data_home);
    if result.is_err() {
        fs::remove_file(&source).unwrap();
    }
    result.unwrap();

    let root = volume_trash(&shm).unwrap();
    assert_eq!(
        fs::read(root.join("files").join(source.file_name().unwrap())).unwrap(),
        b"content"
    );
    let info_path = root.join("info").join(format!("{name}.trashinfo"));
    assert_eq!(restore_path(&shm, &info_path).unwrap(), source);
    assert!(!source.exists());
    assert!(!source_dir.join(format!(".Trash-{uid}")).exists());
    fs::remove_file(root.join("files").join(source.file_name().unwrap())).unwrap();
    fs::remove_file(info_path).unwrap();
    if !root_existed {
        let _ = fs::remove_dir(root.join("files"));
        let _ = fs::remove_dir(root.join("info"));
        let _ = fs::remove_dir(root);
    }
    fs::remove_dir(source_dir).unwrap();
    fs::remove_dir_all(data_home).unwrap();
}
