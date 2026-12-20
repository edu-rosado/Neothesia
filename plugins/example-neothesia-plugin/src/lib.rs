use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use extism_pdk::{FnResult, json, plugin_fn};
use neothesia_plugin_api::{
    OverlayAlign, OverlayCommand, PluginAction, PluginCallResponse, PluginEvent, PluginHostInfo,
    PluginLogLevel, PluginMouseButton, PointerPhase,
};

static SHOW_OVERLAY: AtomicBool = AtomicBool::new(true);
static NOTE_CLICKS: AtomicU64 = AtomicU64::new(0);

#[plugin_fn]
pub fn neothesia_plugin_init(input: String) -> FnResult<String> {
    let host: PluginHostInfo = json::from_str(&input)?;
    respond(vec![
        PluginAction::Log {
            level: PluginLogLevel::Info,
            message: format!(
                "example plugin initialized on {} {} using API {}",
                host.host_name, host.host_version, host.api_version
            ),
        },
        PluginAction::RegisterTopBarButton {
            button_id: "toggle-overlay".into(),
            label: "Example".into(),
        },
        PluginAction::ShowStatus {
            message: "Example plugin loaded".into(),
        },
    ])
}

#[plugin_fn]
pub fn neothesia_plugin_event(input: String) -> FnResult<String> {
    let event: PluginEvent = json::from_str(&input)?;
    let actions = match event {
        PluginEvent::PluginEnabled => Vec::new(),
        PluginEvent::SongLoaded { song } => {
            let clicks = song
                .plugin_data
                .as_deref()
                .and_then(|data| serde_json::from_str::<serde_json::Value>(data).ok())
                .and_then(|data| data["example_note_clicks"].as_u64())
                .unwrap_or(0);
            NOTE_CLICKS.store(clicks, Ordering::Relaxed);

            let storage = song.plugin_data.unwrap_or_else(|| "none".into());
            vec![
                PluginAction::Log {
                    level: PluginLogLevel::Info,
                    message: format!(
                        "song loaded: {} ({} tracks, {} notes, key {}, stored data: {})",
                        song.name, song.track_count, song.note_count, song.song_key, storage
                    ),
                },
                PluginAction::ShowStatus {
                    message: format!("Example plugin saw song: {}", song.name),
                },
            ]
        }
        PluginEvent::SongUnloaded { song_key } => vec![
            PluginAction::Log {
                level: PluginLogLevel::Info,
                message: format!("song unloaded: {song_key}"),
            },
            PluginAction::SetOverlay {
                commands: Vec::new(),
            },
        ],
        PluginEvent::PlaybackFrame { frame } => {
            if !SHOW_OVERLAY.load(Ordering::Relaxed) {
                return respond(vec![PluginAction::SetOverlay {
                    commands: Vec::new(),
                }]);
            }

            let mut commands = vec![
                OverlayCommand::Rect {
                    x: 10.0,
                    y: 80.0,
                    width: 180.0,
                    height: 26.0,
                    color: [20, 20, 24, 180],
                    corner_radius: 6.0,
                },
                OverlayCommand::Text {
                    x: 16.0,
                    y: 80.0,
                    width: 168.0,
                    height: 26.0,
                    text: format!("example overlay: {:.1}s", frame.time_ms / 1000.0),
                    font_size: 15.0,
                    color: [255, 255, 255, 230],
                    horizontal_align: OverlayAlign::Start,
                    vertical_align: OverlayAlign::Center,
                },
            ];

            // Mark note leading edges with small rounded squares. The point of this
            // reference plugin is API verification, not visual polish.
            for note in frame.notes.iter().take(100) {
                commands.push(OverlayCommand::Rect {
                    x: note.geometry.center_x - 3.0,
                    y: note.geometry.leading_y - 3.0,
                    width: 6.0,
                    height: 6.0,
                    color: [255, 255, 255, 170],
                    corner_radius: 3.0,
                });
            }

            vec![PluginAction::SetOverlay { commands }]
        }
        PluginEvent::PointerInput { pointer } => {
            if pointer.phase != PointerPhase::Pressed || pointer.button != PluginMouseButton::Left {
                return respond(Vec::new());
            }

            let Some(note) = pointer.note else {
                return respond(Vec::new());
            };

            let clicks = NOTE_CLICKS.fetch_add(1, Ordering::Relaxed) + 1;
            let data = format!(
                "{{\"example_note_clicks\":{clicks},\"last_note\":{{\"track_id\":{},\"note_id\":{},\"note\":{}}}}}",
                note.track_id, note.note_id, note.note
            );
            vec![
                PluginAction::SaveSongData { data },
                PluginAction::ShowStatus {
                    message: format!(
                        "clicked note {} (track {}, id {})",
                        note.note, note.track_id, note.note_id
                    ),
                },
            ]
        }
        PluginEvent::TopBarButtonClicked { button_id } if button_id == "toggle-overlay" => {
            let enabled = !SHOW_OVERLAY.load(Ordering::Relaxed);
            SHOW_OVERLAY.store(enabled, Ordering::Relaxed);
            vec![
                PluginAction::ShowStatus {
                    message: format!(
                        "example overlay {}",
                        if enabled { "enabled" } else { "disabled" }
                    ),
                },
                PluginAction::SetOverlay {
                    commands: Vec::new(),
                },
            ]
        }
        PluginEvent::TopBarButtonClicked { .. } => Vec::new(),
    };
    respond(actions)
}

#[plugin_fn]
pub fn neothesia_plugin_shutdown(_input: String) -> FnResult<String> {
    respond(vec![PluginAction::Log {
        level: PluginLogLevel::Info,
        message: "example plugin shut down".into(),
    }])
}

fn respond(actions: Vec<PluginAction>) -> FnResult<String> {
    Ok(json::to_string(&PluginCallResponse { actions })?)
}
