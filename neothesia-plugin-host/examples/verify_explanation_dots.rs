use std::{
    fs,
    path::PathBuf,
    time::{SystemTime, UNIX_EPOCH},
};

use neothesia_plugin_host::{
    PluginHostRequest, PluginManager,
    api::{
        KeyboardInput, PlaybackFrame, PluginEvent, PluginExportResult, PluginIcon,
        PluginImportResult, PluginMouseButton, PluginNote, PluginTrack, PointerInput, PointerPhase,
        ScrollInput, SongSummary,
    },
    install_package,
};

const SONG_KEY: &str = "sha256:dots-test";
const DOT_TIME_NS: i64 = 2_000_000_000;

fn main() {
    let Some(package) = std::env::args().nth(1).map(PathBuf::from) else {
        eprintln!("usage: verify_explanation_dots <explanation-dots-package.zip>");
        std::process::exit(2);
    };

    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let root = std::env::temp_dir().join(format!(
        "neothesia-dots-verify-{}-{nanos}",
        std::process::id()
    ));
    let plugins_dir = root.join("plugins");
    fs::create_dir_all(&plugins_dir).unwrap();

    let manifest = install_package(&package, &plugins_dir).unwrap();
    assert_eq!(manifest.id, "edu-rosado.explanation-dots");

    let mut manager = PluginManager::new(Some(plugins_dir), "explanation-dots-verify");
    manager.set_enabled(&manifest.id, true).unwrap();
    let top_bar_buttons = manager.top_bar_buttons();
    assert_eq!(top_bar_buttons.len(), 1);
    assert_eq!(top_bar_buttons[0].label, "");
    assert_eq!(top_bar_buttons[0].icon, Some(PluginIcon::ChatSquareText));

    let song = song();
    manager.dispatch_event(&PluginEvent::SongSelected { song: song.clone() });
    manager.dispatch_event(&PluginEvent::SongLoaded { song: song.clone() });
    dispatch_frame(&mut manager);
    assert_eq!(manager.overlay_commands().len(), 0);
    assert_eq!(manager.ui_overlay_commands().len(), 0);

    // Enable creation mode through the first menu row. Unlike finger labeling,
    // this must not ask the host to pause playback.
    click_dots_button(&mut manager);
    assert!(manager.wants_top_bar_expanded());
    let consumed = pointer_click(&mut manager, 1100.0, 96.0, 0);
    assert!(consumed, "creation menu row should be consumed");
    assert!(
        !manager
            .take_host_requests()
            .iter()
            .any(|request| matches!(request, PluginHostRequest::PausePlayback { .. })),
        "creation mode must not pause playback"
    );
    click_dots_button(&mut manager);
    assert!(!manager.wants_top_bar_expanded());

    // Create a draft at two seconds. Nothing is persisted until Save is clicked.
    let consumed = pointer_click(&mut manager, 600.0, 250.0, DOT_TIME_NS);
    assert!(consumed, "creation click should be consumed");
    dispatch_frame(&mut manager);
    assert!(
        !manager.ui_overlay_commands().is_empty(),
        "editor popup should use the high-priority UI overlay plane"
    );
    assert!(
        manager
            .load_song_data(&manifest.id, SONG_KEY)
            .unwrap()
            .is_none(),
        "draft must not be persisted before save"
    );

    type_text(&mut manager, "hello");
    dispatch_frame(&mut manager);
    assert!(
        manager.ui_overlay_commands().iter().any(|command| matches!(
            command,
            neothesia_plugin_host::api::OverlayCommand::Text {
                text,
                caret: Some(caret),
                ..
            } if text == "hello" && caret.byte_index == 5
        )),
        "editor text should carry a host-rendered caret at the end of hello"
    );
    key(&mut manager, "space", Some(" "), PointerPhase::Pressed);
    key(&mut manager, "space", Some(" "), PointerPhase::Released);
    type_text(&mut manager, "world");

    // The editor popup for this anchor places Save at approximately (1026,403).
    let consumed = pointer_click(&mut manager, 1026.0, 403.0, 0);
    assert!(consumed, "save click should be consumed");
    let stored = stored_data(&manager, &manifest.id);
    assert_eq!(stored["dots"].as_array().unwrap().len(), 1);
    assert_eq!(stored["dots"][0]["time_ns"], DOT_TIME_NS as u64);
    assert_eq!(stored["dots"][0]["text"], "hello world");

    // The two-second dot is at y=176 in the synthetic 1-second, 400 px/s frame.
    dispatch_frame(&mut manager);
    assert!(manager.overlay_commands().len() >= 3);
    assert!(
        manager.ui_overlay_commands().is_empty(),
        "dots themselves should remain in the ordinary content overlay plane"
    );
    let consumed = pointer_click(&mut manager, 1263.0, 176.0, 0);
    assert!(consumed, "dot click should be consumed");

    // Viewer mode must not capture Space; the host pause shortcut remains available.
    assert!(!key(
        &mut manager,
        "space",
        Some(" "),
        PointerPhase::Pressed
    ));
    assert!(!key(
        &mut manager,
        "space",
        Some(" "),
        PointerPhase::Released
    ));

    // Open the editor, append an exclamation mark, and save.
    let consumed = pointer_click(&mut manager, 1041.0, 393.0, 0);
    assert!(consumed, "edit click should be consumed");
    type_text(&mut manager, "!");
    let consumed = pointer_click(&mut manager, 1201.0, 393.0, 0);
    assert!(consumed, "editor save click should be consumed");
    assert_eq!(
        stored_data(&manager, &manifest.id)["dots"][0]["text"],
        "hello world!"
    );

    // Export and validate the portable document.
    click_dots_button(&mut manager);
    pointer_click(&mut manager, 1100.0, 186.0, 0);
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
    assert_eq!(file_name, "dots-test.explanation-dots.json");
    let exported_json: serde_json::Value = serde_json::from_str(exported).unwrap();
    assert_eq!(exported_json["format"], "neothesia-explanation-dots");
    assert_eq!(exported_json["version"], 1);
    assert_eq!(exported_json["dots"].as_array().unwrap().len(), 1);
    assert!(exported_json.get("local_preferences").is_none());
    manager.dispatch_event(&PluginEvent::FileExportFinished {
        request_id: "dots-export".into(),
        result: PluginExportResult::Saved,
    });

    // Delete requires a second confirming click.
    pointer_click(&mut manager, 1263.0, 176.0, 0);
    pointer_click(&mut manager, 1201.0, 393.0, 0);
    assert_eq!(
        stored_data(&manager, &manifest.id)["dots"]
            .as_array()
            .unwrap()
            .len(),
        1,
        "first delete click should only request confirmation"
    );
    pointer_click(&mut manager, 1201.0, 393.0, 0);
    assert_eq!(
        stored_data(&manager, &manifest.id)["dots"]
            .as_array()
            .unwrap()
            .len(),
        0
    );

    // Import the exported document and confirm replacement.
    click_dots_button(&mut manager);
    pointer_click(&mut manager, 1100.0, 156.0, 0);
    let requests = manager.take_host_requests();
    assert!(
        requests
            .iter()
            .any(|request| matches!(request, PluginHostRequest::ImportFile { .. })),
        "import menu row did not produce an import request"
    );
    manager.dispatch_event(&PluginEvent::FileImportFinished {
        request_id: "dots-import".into(),
        result: PluginImportResult::Loaded {
            content: exported.clone(),
        },
    });
    dispatch_frame(&mut manager);
    assert!(
        !manager.ui_overlay_commands().is_empty(),
        "import confirmation should use the high-priority UI overlay plane"
    );

    // Matching-hash import dialog places Import at approximately (807,336).
    let consumed = pointer_click(&mut manager, 807.0, 336.0, 0);
    assert!(consumed, "import confirmation should be consumed");
    let stored = stored_data(&manager, &manifest.id);
    assert_eq!(stored["dots"].as_array().unwrap().len(), 1);
    assert_eq!(stored["dots"][0]["text"], "hello world!");

    // A duplicate/too-close timestamp is rejected rather than overlapping.
    pointer_click(&mut manager, 600.0, 250.0, DOT_TIME_NS);
    assert_eq!(
        stored_data(&manager, &manifest.id)["dots"]
            .as_array()
            .unwrap()
            .len(),
        1
    );

    // Visibility is persisted and hides all markers.
    click_dots_button(&mut manager);
    pointer_click(&mut manager, 1100.0, 126.0, 0);
    click_dots_button(&mut manager);
    dispatch_frame(&mut manager);
    assert_eq!(manager.overlay_commands().len(), 0);
    assert_eq!(
        stored_data(&manager, &manifest.id)["local_preferences"]["explanation_dots_visible"],
        false
    );

    click_dots_button(&mut manager);
    pointer_click(&mut manager, 1100.0, 126.0, 0);
    click_dots_button(&mut manager);
    dispatch_frame(&mut manager);
    assert!(manager.overlay_commands().len() >= 3);

    // Verify automatic host-managed persistence across an unload/select/load cycle.
    manager.dispatch_event(&PluginEvent::SongUnloaded {
        song_key: SONG_KEY.into(),
    });
    manager.dispatch_event(&PluginEvent::SongSelected { song: song.clone() });
    manager.dispatch_event(&PluginEvent::SongLoaded { song });
    dispatch_frame(&mut manager);
    assert!(
        manager.overlay_commands().len() >= 3,
        "explanation dot should survive reload"
    );

    // Long explanations remain editable: typing at the end automatically scrolls
    // enough to keep the host-rendered caret inside the editor viewport.
    pointer_click(&mut manager, 1263.0, 176.0, 0);
    pointer_click(&mut manager, 1041.0, 393.0, 0);
    let filler = "vertical scrolling makes this long explanation readable. ".repeat(18);
    assert!(filler.len() > 900);
    type_text(&mut manager, &filler);
    dispatch_frame(&mut manager);
    let editor_scroll = long_text_scroll(&manager);
    assert!(
        editor_scroll > 0.0,
        "typing at the end of a long editor document should auto-scroll, got {editor_scroll}"
    );
    assert!(
        manager.ui_overlay_commands().iter().any(|command| matches!(
            command,
            neothesia_plugin_host::api::OverlayCommand::Text {
                text,
                caret: Some(_),
                ..
            } if text.starts_with("hello world!")
        )),
        "scrolled editor should retain a host-rendered caret"
    );

    // Positive wheel deltas move upward through editor content.
    scroll(&mut manager, 1000.0, 200.0, 500.0);
    dispatch_frame(&mut manager);
    assert_eq!(
        long_text_scroll(&manager),
        0.0,
        "large upward scroll should return the editor to the beginning"
    );

    // Save the long text, reopen the stationary viewer, and scroll it downward.
    pointer_click(&mut manager, 1201.0, 393.0, 0);
    assert!(
        stored_data(&manager, &manifest.id)["dots"][0]["text"]
            .as_str()
            .unwrap()
            .len()
            > 900
    );
    pointer_click(&mut manager, 1263.0, 176.0, 0);
    dispatch_frame(&mut manager);
    assert_eq!(long_text_scroll(&manager), 0.0);
    scroll(&mut manager, 1000.0, 200.0, -500.0);
    dispatch_frame(&mut manager);
    let viewer_scroll = long_text_scroll(&manager);
    assert!(
        viewer_scroll > 0.0,
        "viewer should scroll downward, got {viewer_scroll}"
    );
    scroll(&mut manager, 1000.0, 200.0, 500.0);
    dispatch_frame(&mut manager);
    assert_eq!(long_text_scroll(&manager), 0.0);

    for plugin in manager.plugins() {
        assert!(
            matches!(plugin.status, neothesia_plugin_host::PluginStatus::Active),
            "plugin unexpectedly disabled: {}",
            plugin.status.label()
        );
    }

    println!("explanation dots end-to-end verification passed");
    println!("status: {}", manager.latest_status().unwrap_or("none"));

    drop(manager);
    fs::remove_dir_all(root).ok();
}

fn song() -> SongSummary {
    SongSummary {
        name: "dots-test.mid".into(),
        song_key: SONG_KEY.into(),
        content_hash: Some("dots-test".into()),
        track_count: 1,
        note_count: 1,
        duration_ms: 30_000,
        tracks: vec![PluginTrack {
            track_id: 0,
            track_color_id: 0,
            note_count: 1,
            has_drums: false,
            has_other_than_drums: true,
        }],
        notes: vec![PluginNote {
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
        }],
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
            notes: Vec::new(),
        },
    });
}

fn click_dots_button(manager: &mut PluginManager) {
    manager.dispatch_event(&PluginEvent::TopBarButtonClicked {
        button_id: "dots-menu".into(),
    });
}

fn pointer_click(manager: &mut PluginManager, x: f32, y: f32, waterfall_time_ns: i64) -> bool {
    let press = manager.dispatch_event(&PluginEvent::PointerInput {
        pointer: PointerInput {
            song_key: SONG_KEY.into(),
            phase: PointerPhase::Pressed,
            button: PluginMouseButton::Left,
            x,
            y,
            time_ms: 1000.0,
            waterfall_time_ns,
            note: None,
        },
    });
    let release = manager.dispatch_event(&PluginEvent::PointerInput {
        pointer: PointerInput {
            song_key: SONG_KEY.into(),
            phase: PointerPhase::Released,
            button: PluginMouseButton::Left,
            x,
            y,
            time_ms: 1000.0,
            waterfall_time_ns,
            note: None,
        },
    });
    press || release
}

fn scroll(manager: &mut PluginManager, x: f32, y: f32, delta_y: f32) -> bool {
    manager.dispatch_event(&PluginEvent::ScrollInput {
        input: ScrollInput {
            song_key: SONG_KEY.into(),
            x,
            y,
            delta_x: 0.0,
            delta_y,
            time_ms: 1000.0,
        },
    })
}

fn long_text_scroll(manager: &PluginManager) -> f32 {
    manager
        .ui_overlay_commands()
        .iter()
        .find_map(|command| match command {
            neothesia_plugin_host::api::OverlayCommand::Text { text, scroll_y, .. }
                if text.starts_with("hello world!") =>
            {
                Some(*scroll_y)
            }
            _ => None,
        })
        .expect("expected a scrollable long explanation text command")
}

fn type_text(manager: &mut PluginManager, text: &str) {
    for ch in text.chars() {
        let text = ch.to_string();
        key(manager, &text, Some(&text), PointerPhase::Pressed);
        key(manager, &text, Some(&text), PointerPhase::Released);
    }
}

fn key(
    manager: &mut PluginManager,
    key_name: &str,
    text: Option<&str>,
    phase: PointerPhase,
) -> bool {
    manager.dispatch_event(&PluginEvent::KeyboardInput {
        input: KeyboardInput {
            song_key: SONG_KEY.into(),
            phase,
            key: key_name.into(),
            text: text.map(str::to_string),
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
