use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

use neothesia_plugin_host::{PluginManager, PluginStatus, install_package};

struct TestDir(PathBuf);

impl TestDir {
    fn new() -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "neothesia-plugin-host-test-{}-{nanos}",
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

fn test_manifest() -> serde_json::Value {
    serde_json::json!({
        "format": "neothesia-plugin",
        "manifest_version": 1,
        "id": "neothesia.test-plugin",
        "name": "Test Plugin",
        "version": "0.1.0",
        "description": "Installation test fixture",
        "authors": [],
        "api_version": 1,
        "wasm": "test_plugin.wasm",
        "permissions": []
    })
}

fn write_package(path: &Path, manifest: &serde_json::Value, wasm: &[u8]) {
    let file = fs::File::create(path).unwrap();
    let mut writer = zip::ZipWriter::new(file);
    let options = zip::write::SimpleFileOptions::default();

    writer.start_file("plugin.json", options).unwrap();
    writer
        .write_all(serde_json::to_string_pretty(manifest).unwrap().as_bytes())
        .unwrap();

    writer.start_file("test_plugin.wasm", options).unwrap();
    writer.write_all(wasm).unwrap();
    writer.finish().unwrap();
}

#[test]
fn installs_valid_package_layout() {
    let root = TestDir::new();
    let package = root.path().join("test-plugin.zip");
    let plugins_dir = root.path().join("plugins");
    write_package(&package, &test_manifest(), b"not real wasm");

    let manifest = install_package(&package, &plugins_dir).unwrap();

    assert_eq!(manifest.id, "neothesia.test-plugin");
    assert!(
        plugins_dir
            .join("neothesia.test-plugin/plugin.json")
            .exists()
    );
    assert!(
        plugins_dir
            .join("neothesia.test-plugin/test_plugin.wasm")
            .exists()
    );
}

#[test]
fn rejects_duplicate_installation() {
    let root = TestDir::new();
    let package = root.path().join("test-plugin.zip");
    let plugins_dir = root.path().join("plugins");
    write_package(&package, &test_manifest(), b"not real wasm");

    install_package(&package, &plugins_dir).unwrap();
    let err = install_package(&package, &plugins_dir).unwrap_err();
    assert!(err.to_string().contains("already installed"));
}

#[test]
fn scans_plugins_and_persists_activation_state() {
    let root = TestDir::new();
    let package = root.path().join("test-plugin.zip");
    let plugins_dir = root.path().join("plugins");
    write_package(&package, &test_manifest(), b"not real wasm");
    install_package(&package, &plugins_dir).unwrap();

    let mut manager = PluginManager::new(Some(plugins_dir.clone()), "test-host");
    let plugins = manager.plugins();
    assert_eq!(plugins.len(), 1);
    assert_eq!(plugins[0].id, "neothesia.test-plugin");
    assert!(!plugins[0].enabled);
    assert_eq!(plugins[0].status, PluginStatus::Inactive);

    // The fixture intentionally contains invalid WASM. Activation state should still
    // be written, while the runtime error should be exposed instead of crashing.
    manager.set_enabled("neothesia.test-plugin", true).unwrap();
    let plugins = manager.plugins();
    assert!(plugins[0].enabled);
    assert!(matches!(plugins[0].status, PluginStatus::Error(_)));
    assert!(root.path().join("plugins.json").exists());

    manager.set_enabled("neothesia.test-plugin", false).unwrap();
    let plugins = manager.plugins();
    assert!(!plugins[0].enabled);
    // The previous startup error remains visible so users can diagnose why activation failed.
    assert!(matches!(plugins[0].status, PluginStatus::Error(_)));
}

#[test]
fn rejects_unknown_api_v2_permissions() {
    let root = TestDir::new();
    let package = root.path().join("test-plugin.zip");
    let plugins_dir = root.path().join("plugins");
    let mut manifest = test_manifest();
    manifest["api_version"] = serde_json::json!(2);
    manifest["permissions"] = serde_json::json!(["filesystem.read"]);
    write_package(&package, &manifest, b"not real wasm");

    let err = install_package(&package, &plugins_dir).unwrap_err();
    assert!(format!("{err:#}").contains("unknown plugin permission"));
}

#[test]
fn uninstalls_installed_plugin() {
    let root = TestDir::new();
    let package = root.path().join("test-plugin.zip");
    let plugins_dir = root.path().join("plugins");
    write_package(&package, &test_manifest(), b"not real wasm");
    install_package(&package, &plugins_dir).unwrap();

    let mut manager = PluginManager::new(Some(plugins_dir.clone()), "test-host");
    manager.uninstall("neothesia.test-plugin").unwrap();

    assert!(manager.plugins().is_empty());
    assert!(!plugins_dir.join("neothesia.test-plugin").exists());
}

#[test]
fn reports_invalid_installed_manifests_as_scan_errors() {
    let root = TestDir::new();
    let plugins_dir = root.path().join("plugins");
    let broken_dir = plugins_dir.join("broken");
    fs::create_dir_all(&broken_dir).unwrap();
    fs::write(broken_dir.join("plugin.json"), b"{ invalid json").unwrap();

    let manager = PluginManager::new(Some(plugins_dir), "test-host");
    assert!(manager.plugins().is_empty());
    assert_eq!(manager.scan_errors().len(), 1);
}
