use std::{
    fs,
    path::PathBuf,
    time::{SystemTime, UNIX_EPOCH},
};

use neothesia_plugin_host::{
    PluginHostRequest, PluginManager,
    api::{
        KeyboardInput, NoteGeometry, NoteHit, PlaybackFrame, PluginEvent, PluginExportResult,
        PluginIcon, PluginImportResult, PluginMouseButton, PluginNote, PluginTrack, PointerInput,
        PointerPhase, SongSummary, VisibleNote,
    },
    install_package,
};

const SONG_KEY: &str = "sha256:finger-test";
const GEOMETRY: NoteGeometry = NoteGeometry {
    x: 100.0,
    y: 200.0,
    width: 20.0,
    height: 80.0,
    center_x: 110.0,
    leading_y: 280.0,
};

fn main() {
    let Some(package) = std::env::args().nth(1).map(PathBuf::from) else {
        eprintln!("usage: verify_finger_plugin <finger-plugin-package.zip>");
        std::process::exit(2);
    };

    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = std::env::temp_dir().join(format!(
        "neothesia-finger-verify-{}-{nanos}",
        std::process::id()
    ));
    let plugins_dir = root.join("plugins");
    fs::create_dir_all(&plugins_dir).unwrap();

    let manifest = install_package(&package, &plugins_dir).unwrap();
    assert_eq!(manifest.id, "edu-rosado.finger-numbers");

    let mut manager = PluginManager::new(Some(plugins_dir), "finger-plugin-verify");
    manager.set_enabled(&manifest.id, true).unwrap();
    let top_bar_buttons = manager.top_bar_buttons();
    assert_eq!(top_bar_buttons.len(), 1);
    assert_eq!(top_bar_buttons[0].label, "");
    assert_eq!(top_bar_buttons[0].icon, Some(PluginIcon::Fingerprint));

    let song = song();
    manager.dispatch_event(&PluginEvent::SongSelected { song: song.clone() });
    assert_eq!(manager.track_badges(SONG_KEY, 0).len(), 3);
    assert_active_badge(&manager, "hand-unknown", [78, 78, 86]);

    manager.dispatch_event(&PluginEvent::TrackBadgeClicked {
        song_key: SONG_KEY.into(),
        track_id: 0,
        badge_id: "hand-left".into(),
    });
    assert_active_badge(&manager, "hand-left", [55, 115, 215]);

    // Loading the song must preserve the hand assignment saved from the menu.
    manager.dispatch_event(&PluginEvent::SongLoaded { song: song.clone() });
    assert_active_badge(&manager, "hand-left", [55, 115, 215]);

    dispatch_frame(&mut manager);
    assert_eq!(manager.overlay_commands().len(), 0);

    // Open the finger menu and enable labeling mode through its first row.
    click_finger_button(&mut manager);
    assert!(manager.wants_top_bar_expanded());
    dispatch_frame(&mut manager);
    assert!(!manager.overlay_commands().is_empty());

    let consumed = pointer_click(&mut manager, 1100.0, 96.0, None);
    assert!(consumed, "menu row click should be consumed");
    let requests = manager.take_host_requests();
    assert!(
        requests
            .iter()
            .any(|request| matches!(request, PluginHostRequest::PausePlayback { .. })),
        "entering labeling mode should request playback pause"
    );

    click_finger_button(&mut manager);
    assert!(!manager.wants_top_bar_expanded());

    // Click a note, then use the popup keyboard accelerator to assign finger 3.
    let consumed = pointer_click(&mut manager, 110.0, 250.0, Some(note_hit(0)));
    assert!(consumed, "note click in labeling mode should be consumed");
    dispatch_frame(&mut manager);
    assert!(!manager.overlay_commands().is_empty());

    let press_consumed = key(&mut manager, "3", PointerPhase::Pressed);
    let release_consumed = key(&mut manager, "3", PointerPhase::Released);
    assert!(press_consumed && release_consumed);

    let stored = stored_data(&manager, &manifest.id);
    assert_eq!(stored["notes"][0]["finger"], 3);
    assert_eq!(stored["notes"][0]["note_index"], 0);
    assert_eq!(stored["track_hands"][0]["hand"], "left");

    dispatch_frame(&mut manager);
    assert!(
        manager.overlay_commands().len() >= 2,
        "annotated note should produce badge rectangle and digit text"
    );

    // Toggle visibility off and verify that note digits disappear after the menu closes.
    click_finger_button(&mut manager);
    let consumed = pointer_click(&mut manager, 1100.0, 126.0, None);
    assert!(consumed);
    click_finger_button(&mut manager);
    dispatch_frame(&mut manager);
    assert_eq!(manager.overlay_commands().len(), 0);
    assert_eq!(
        stored_data(&manager, &manifest.id)["local_preferences"]["finger_numbers_visible"],
        false
    );

    // Turn visibility back on.
    click_finger_button(&mut manager);
    pointer_click(&mut manager, 1100.0, 126.0, None);
    click_finger_button(&mut manager);
    dispatch_frame(&mut manager);
    assert!(manager.overlay_commands().len() >= 2);

    // Export through the host-mediated request queue and validate the document.
    click_finger_button(&mut manager);
    pointer_click(&mut manager, 1100.0, 186.0, None);
    let requests = manager.take_host_requests();
    let export = requests.iter().find_map(|request| match request {
        PluginHostRequest::ExportFile {
            suggested_file_name,
            data,
            ..
        } => Some((suggested_file_name, data)),
        _ => None,
    });
    let Some((file_name, exported)) = export else {
        panic!("export menu row did not produce an export request");
    };
    assert_eq!(file_name, "finger-test.fingers.json");
    let exported_json: serde_json::Value = serde_json::from_str(exported).unwrap();
    assert_eq!(exported_json["format"], "neothesia-fingerings");
    assert_eq!(exported_json["version"], 1);
    assert_eq!(exported_json["notes"].as_array().unwrap().len(), 1);
    assert!(exported_json.get("local_preferences").is_none());
    manager.dispatch_event(&PluginEvent::FileExportFinished {
        request_id: "finger-export".into(),
        result: PluginExportResult::Saved,
    });

    // Clear the annotation, then import the exported document and confirm replacement.
    pointer_click(&mut manager, 110.0, 250.0, Some(note_hit(0)));
    key(&mut manager, "0", PointerPhase::Pressed);
    key(&mut manager, "0", PointerPhase::Released);
    assert_eq!(
        stored_data(&manager, &manifest.id)["notes"]
            .as_array()
            .unwrap()
            .len(),
        0
    );

    click_finger_button(&mut manager);
    pointer_click(&mut manager, 1100.0, 156.0, None);
    let requests = manager.take_host_requests();
    assert!(
        requests
            .iter()
            .any(|request| matches!(request, PluginHostRequest::ImportFile { .. })),
        "import menu row did not produce an import request"
    );
    manager.dispatch_event(&PluginEvent::FileImportFinished {
        request_id: "finger-import".into(),
        result: PluginImportResult::Loaded {
            content: exported.clone(),
        },
    });
    dispatch_frame(&mut manager);
    assert!(!manager.overlay_commands().is_empty());

    // For the 1280x576 test viewport and a matching hash, the Import button is
    // centered at approximately (797,334) in the plugin's declarative dialog.
    let consumed = pointer_click(&mut manager, 797.0, 334.0, None);
    assert!(consumed, "confirmation click should be consumed");
    let stored = stored_data(&manager, &manifest.id);
    assert_eq!(stored["notes"].as_array().unwrap().len(), 1);
    assert_eq!(stored["notes"][0]["finger"], 3);

    // Verify automatic host-managed persistence across an unload/select/load cycle.
    manager.dispatch_event(&PluginEvent::SongUnloaded {
        song_key: SONG_KEY.into(),
    });
    manager.dispatch_event(&PluginEvent::SongSelected { song: song.clone() });
    manager.dispatch_event(&PluginEvent::SongLoaded { song });
    dispatch_frame(&mut manager);
    assert!(
        manager.overlay_commands().len() >= 2,
        "annotation should survive reload"
    );
    assert_active_badge(&manager, "hand-left", [55, 115, 215]);

    for plugin in manager.plugins() {
        assert!(
            matches!(plugin.status, neothesia_plugin_host::PluginStatus::Active),
            "plugin unexpectedly disabled: {}",
            plugin.status.label()
        );
    }

    println!("finger plugin end-to-end verification passed");
    println!("status: {}", manager.latest_status().unwrap_or("none"));

    drop(manager);
    fs::remove_dir_all(root).ok();
}

fn assert_active_badge(manager: &PluginManager, badge_id: &str, color: [u8; 3]) {
    let badge = manager
        .track_badges(SONG_KEY, 0)
        .into_iter()
        .find(|badge| badge.badge_id == badge_id)
        .expect("expected track badge");
    assert_eq!(badge.color, color);
}

fn song() -> SongSummary {
    let notes = vec![
        PluginNote {
            note_id: 0,
            track_id: 0,
            track_color_id: 0,
            channel: 0,
            note: 60,
            velocity: 100,
            start_ms: 1000.0,
            end_ms: 1500.0,
            duration_ms: 500.0,
            start_ns: 1_000_000_000,
            end_ns: 1_500_000_000,
            duration_ns: 500_000_000,
        },
        PluginNote {
            note_id: 0,
            track_id: 1,
            track_color_id: 1,
            channel: 1,
            note: 64,
            velocity: 100,
            start_ms: 1600.0,
            end_ms: 2100.0,
            duration_ms: 500.0,
            start_ns: 1_600_000_000,
            end_ns: 2_100_000_000,
            duration_ns: 500_000_000,
        },
    ];

    SongSummary {
        name: "finger-test.mid".into(),
        song_key: SONG_KEY.into(),
        content_hash: Some("finger-test".into()),
        track_count: 2,
        note_count: notes.len(),
        duration_ms: 30_000,
        tracks: vec![
            PluginTrack {
                track_id: 0,
                track_color_id: 0,
                note_count: 1,
                has_drums: false,
                has_other_than_drums: true,
            },
            PluginTrack {
                track_id: 1,
                track_color_id: 1,
                note_count: 1,
                has_drums: false,
                has_other_than_drums: true,
            },
        ],
        notes,
        plugin_data: None,
    }
}

fn dispatch_frame(manager: &mut PluginManager) {
    manager.dispatch_event(&PluginEvent::PlaybackFrame {
        frame: PlaybackFrame {
            song_key: SONG_KEY.into(),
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
            notes: vec![VisibleNote {
                note_id: 0,
                track_id: 0,
                note: 60,
                geometry: GEOMETRY,
            }],
        },
    });
}

fn note_hit(note_id: u32) -> NoteHit {
    NoteHit {
        note_id,
        track_id: 0,
        note: 60,
        geometry: GEOMETRY,
    }
}

fn click_finger_button(manager: &mut PluginManager) {
    manager.dispatch_event(&PluginEvent::TopBarButtonClicked {
        button_id: "finger-menu".into(),
    });
}

fn pointer_click(manager: &mut PluginManager, x: f32, y: f32, note: Option<NoteHit>) -> bool {
    manager.dispatch_event(&PluginEvent::PointerInput {
        pointer: PointerInput {
            song_key: SONG_KEY.into(),
            phase: PointerPhase::Pressed,
            button: PluginMouseButton::Left,
            x,
            y,
            time_ms: 1000.0,
            waterfall_time_ns: 0,
            note,
        },
    })
}

fn key(manager: &mut PluginManager, key_name: &str, phase: PointerPhase) -> bool {
    manager.dispatch_event(&PluginEvent::KeyboardInput {
        input: KeyboardInput {
            song_key: SONG_KEY.into(),
            phase,
            key: key_name.into(),
            text: Some(key_name.into()),
            shift: false,
            ctrl: false,
            alt: false,
            super_key: false,
            repeat: false,
        },
    })
}

fn stored_data(manager: &PluginManager, plugin_id: &str) -> serde_json::Value {
    let data = manager
        .load_song_data(plugin_id, SONG_KEY)
        .unwrap()
        .expect("expected plugin song data to exist");
    serde_json::from_str(&data).unwrap()
}
