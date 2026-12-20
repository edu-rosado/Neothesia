use std::{
    fs,
    path::PathBuf,
    time::{SystemTime, UNIX_EPOCH},
};

use neothesia_plugin_host::{PluginManager, api::PluginEvent, api::SongSummary, install_package};

fn main() {
    let Some(package) = std::env::args().nth(1).map(PathBuf::from) else {
        eprintln!("usage: run_plugin_package <plugin-package.zip>");
        std::process::exit(2);
    };

    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = std::env::temp_dir().join(format!(
        "neothesia-plugin-runner-{}-{nanos}",
        std::process::id()
    ));
    let plugins_dir = root.join("plugins");
    fs::create_dir_all(&plugins_dir).unwrap();

    let manifest = install_package(&package, &plugins_dir).unwrap();
    println!("installed {} ({})", manifest.name, manifest.id);

    let mut manager = PluginManager::new(Some(plugins_dir), "plugin-runner");
    manager.set_enabled(&manifest.id, true).unwrap();
    manager.dispatch_event(&PluginEvent::SongLoaded {
        song: SongSummary {
            name: "example.mid".into(),
            track_count: 2,
            note_count: 42,
            duration_ms: 12_000,
        },
    });

    for plugin in manager.plugins() {
        println!(
            "{}: enabled={} status={}",
            plugin.id,
            plugin.enabled,
            plugin.status.label()
        );
    }
    if let Some(status) = manager.latest_status() {
        println!("latest status: {status}");
    }
    for error in manager.scan_errors() {
        println!("scan error: {error}");
    }

    drop(manager);
    fs::remove_dir_all(root).ok();
}
