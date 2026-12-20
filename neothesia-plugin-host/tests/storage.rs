use std::{
    fs,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

use neothesia_plugin_host::storage;

struct TestDir(PathBuf);

impl TestDir {
    fn new() -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "neothesia-plugin-storage-test-{}-{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TestDir {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).ok();
    }
}

#[test]
fn saves_and_loads_plugin_owned_song_data() {
    let root = TestDir::new();
    storage::save_song_data(
        root.path(),
        "neothesia.test-plugin",
        "sha256:test",
        r#"{"annotations":[{"note_id":1,"finger":3}]}"#,
    )
    .unwrap();

    let loaded = storage::load_song_data(root.path(), "neothesia.test-plugin", "sha256:test")
        .unwrap()
        .unwrap();
    let value: serde_json::Value = serde_json::from_str(&loaded).unwrap();
    assert_eq!(value["annotations"][0]["finger"], 3);

    assert!(
        storage::load_song_data(root.path(), "neothesia.test-plugin", "sha256:other")
            .unwrap()
            .is_none()
    );
}

#[test]
fn rejects_non_json_or_oversized_song_data() {
    let root = TestDir::new();
    assert!(
        storage::save_song_data(
            root.path(),
            "neothesia.test-plugin",
            "sha256:test",
            "not json"
        )
        .is_err()
    );

    let oversized = format!("\"{}\"", "x".repeat(1024 * 1024));
    assert!(
        storage::save_song_data(
            root.path(),
            "neothesia.test-plugin",
            "sha256:test",
            &oversized
        )
        .is_err()
    );
}

#[test]
fn exports_and_imports_only_matching_identity() {
    let root = TestDir::new();
    let export = root.path().join("export.json");
    storage::save_song_data(
        root.path(),
        "neothesia.test-plugin",
        "sha256:test",
        r#"{"value":42}"#,
    )
    .unwrap();
    storage::export_song_data(root.path(), "neothesia.test-plugin", "sha256:test", &export)
        .unwrap();
    assert!(export.exists());

    let import_root = TestDir::new();
    storage::import_song_data(
        import_root.path(),
        "neothesia.test-plugin",
        "sha256:test",
        &export,
    )
    .unwrap();
    assert!(
        storage::load_song_data(import_root.path(), "neothesia.test-plugin", "sha256:test")
            .unwrap()
            .is_some()
    );

    assert!(
        storage::import_song_data(
            import_root.path(),
            "neothesia.other-plugin",
            "sha256:test",
            &export,
        )
        .is_err()
    );
    assert!(
        storage::import_song_data(
            import_root.path(),
            "neothesia.test-plugin",
            "sha256:other",
            &export,
        )
        .is_err()
    );
}

#[test]
fn unreadable_existing_data_is_preserved_as_a_corrupt_backup() {
    let root = TestDir::new();
    let path = storage::song_data_file_path(root.path(), "neothesia.test-plugin", "sha256:test");
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, "not valid json").unwrap();

    assert!(storage::load_song_data(root.path(), "neothesia.test-plugin", "sha256:test").is_err());
    assert!(!path.exists());
    let backups = fs::read_dir(path.parent().unwrap())
        .unwrap()
        .filter_map(Result::ok)
        .filter(|entry| {
            entry
                .file_name()
                .to_string_lossy()
                .contains("corrupt-backup")
        })
        .count();
    assert_eq!(backups, 1);
}
