use std::{
    fs,
    path::PathBuf,
    time::{SystemTime, UNIX_EPOCH},
};

use neothesia_plugin_host::{
    PluginManager,
    api::{
        KeyboardInput, NoteGeometry, NoteHit, PlaybackFrame, PluginEvent, PluginExportResult,
        PluginImportResult, PluginMouseButton, PluginNote, PluginTrack, PointerInput, PointerPhase,
        SongSummary, VisibleNote,
    },
    install_package, storage,
};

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

    // Preload existing plugin-owned data so the run also verifies that a newly
    // started runtime receives prior per-song state instead of overwriting it.
    storage::save_song_data(
        &storage::song_data_root(&plugins_dir),
        &manifest.id,
        "sha256:example",
        r#"{"example_note_clicks":41}"#,
    )
    .unwrap();

    let mut manager = PluginManager::new(Some(plugins_dir), "plugin-runner");
    manager.set_enabled(&manifest.id, true).unwrap();

    // Use a moderately large synthetic song so this utility exercises realistic
    // serialization, deserialization, fuel, and memory behavior rather than only
    // the smallest possible payload.
    let notes: Vec<_> = (0..5_000u32)
        .map(|id| PluginNote {
            note_id: id,
            track_id: 0,
            track_color_id: 0,
            channel: 0,
            note: (21 + id % 88) as u8,
            velocity: 96,
            start_ms: f64::from(id) * 10.0,
            end_ms: f64::from(id) * 10.0 + 500.0,
            duration_ms: 500.0,
            start_ns: u64::from(id) * 10_000_000,
            end_ns: u64::from(id) * 10_000_000 + 500_000_000,
            duration_ns: 500_000_000,
        })
        .collect();
    let song = SongSummary {
        name: "example.mid".into(),
        song_key: "sha256:example".into(),
        content_hash: Some("example".into()),
        track_count: 1,
        note_count: notes.len(),
        duration_ms: 30_000,
        tracks: vec![PluginTrack {
            track_id: 0,
            track_color_id: 0,
            note_count: notes.len(),
            has_drums: false,
            has_other_than_drums: true,
        }],
        notes,
        plugin_data: None,
    };
    manager.dispatch_event(&PluginEvent::SongSelected { song: song.clone() });
    println!(
        "track badges after selection: {}",
        manager.track_badges("sha256:example", 0).len()
    );
    manager.dispatch_event(&PluginEvent::TrackBadgeClicked {
        song_key: "sha256:example".into(),
        track_id: 0,
        badge_id: "example-hand".into(),
    });
    println!(
        "track badge after click: {:?}",
        manager
            .track_badges("sha256:example", 0)
            .first()
            .map(|badge| badge.label.as_str())
    );
    manager.dispatch_event(&PluginEvent::SongLoaded { song });

    let pause_consumed = manager.dispatch_event(&PluginEvent::KeyboardInput {
        input: KeyboardInput {
            song_key: "sha256:example".into(),
            phase: PointerPhase::Pressed,
            key: "p".into(),
            text: Some("p".into()),
            shift: true,
            ctrl: true,
            alt: false,
            super_key: false,
            repeat: false,
        },
    });
    println!("ctrl+shift+p consumed: {pause_consumed}");
    println!(
        "host requests after pause shortcut: {}",
        manager.take_host_requests().len()
    );

    for key in ["e", "i"] {
        manager.dispatch_event(&PluginEvent::KeyboardInput {
            input: KeyboardInput {
                song_key: "sha256:example".into(),
                phase: PointerPhase::Pressed,
                key: key.into(),
                text: Some(key.into()),
                shift: true,
                ctrl: true,
                alt: false,
                super_key: false,
                repeat: false,
            },
        });
    }
    println!(
        "host requests after file shortcuts: {}",
        manager.take_host_requests().len()
    );
    manager.dispatch_event(&PluginEvent::FileImportFinished {
        request_id: "example-import".into(),
        result: PluginImportResult::Loaded {
            content: r#"{"imported":true}"#.into(),
        },
    });
    manager.dispatch_event(&PluginEvent::FileExportFinished {
        request_id: "example-export".into(),
        result: PluginExportResult::Saved,
    });

    let geometry = NoteGeometry {
        x: 100.0,
        y: 200.0,
        width: 20.0,
        height: 80.0,
        center_x: 110.0,
        leading_y: 280.0,
    };
    let frame_event = PluginEvent::PlaybackFrame {
        frame: PlaybackFrame {
            song_key: "sha256:example".into(),
            time_ms: 1000.0,
            player_time_ms: 2000.0,
            paused: false,
            finished: false,
            speed_multiplier: 1.0,
            animation_speed: 400.0,
            animation_offset: 0.0,
            viewport_width: 1280.0,
            viewport_height: 720.0,
            keyboard_top: 576.0,
            scale_factor: 1.0,
            notes: (0..100u32)
                .map(|note_id| VisibleNote {
                    note_id,
                    track_id: 0,
                    note: (21 + note_id % 88) as u8,
                    geometry,
                })
                .collect(),
        },
    };
    manager.dispatch_event(&frame_event);

    let frame_start = std::time::Instant::now();
    for _ in 0..100 {
        manager.dispatch_event(&frame_event);
    }
    println!(
        "average frame dispatch over 100 calls: {:?}",
        frame_start.elapsed() / 100
    );
    manager.dispatch_event(&PluginEvent::PointerInput {
        pointer: PointerInput {
            song_key: "sha256:example".into(),
            phase: PointerPhase::Pressed,
            button: PluginMouseButton::Left,
            x: 110.0,
            y: 250.0,
            time_ms: 1000.0,
            waterfall_time_ns: 0,
            note: Some(NoteHit {
                note_id: 0,
                track_id: 0,
                note: 60,
                geometry,
            }),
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
    println!("top-bar buttons: {}", manager.top_bar_buttons().len());
    println!("overlay commands: {}", manager.overlay_commands().len());
    println!(
        "stored song data: {:?}",
        manager.load_song_data(&manifest.id, "sha256:example")
    );
    manager.dispatch_event(&PluginEvent::SongUnloaded {
        song_key: "sha256:example".into(),
    });
    println!(
        "overlay commands after song unload: {}",
        manager.overlay_commands().len()
    );

    if let Some(status) = manager.latest_status() {
        println!("latest status: {status}");
    }
    for error in manager.scan_errors() {
        println!("scan error: {error}");
    }

    drop(manager);
    fs::remove_dir_all(root).ok();
}
