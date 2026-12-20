use serde::{Deserialize, Serialize};

pub const PLUGIN_MANIFEST_FORMAT: &str = "neothesia-plugin";
pub const PLUGIN_MANIFEST_VERSION: u32 = 1;
pub const MIN_PLUGIN_API_VERSION: u32 = 1;
pub const PLUGIN_API_VERSION: u32 = 2;

pub const PLUGIN_INIT_EXPORT: &str = "neothesia_plugin_init";
pub const PLUGIN_SHUTDOWN_EXPORT: &str = "neothesia_plugin_shutdown";
pub const PLUGIN_EVENT_EXPORT: &str = "neothesia_plugin_event";

pub const MAX_WASM_BYTES: u64 = 64 * 1024 * 1024;
pub const MAX_MANIFEST_BYTES: u64 = 1024 * 1024;
pub const MAX_PLUGIN_SONG_DATA_BYTES: usize = 1024 * 1024;
pub const MAX_OVERLAY_COMMANDS: usize = 512;
pub const MAX_OVERLAY_TEXT_CHARS: usize = 256;
pub const MAX_TOP_BAR_BUTTONS_PER_PLUGIN: usize = 4;
pub const MAX_TOP_BAR_BUTTON_LABEL_CHARS: usize = 16;
pub const MAX_UI_ID_CHARS: usize = 64;

pub mod permissions {
    /// Read the full track and note snapshot when a song is loaded.
    pub const SONG_READ: &str = "song.read";
    /// Receive per-frame playback state such as time, speed, pause state, and viewport size.
    pub const PLAYBACK_READ: &str = "playback.read";
    /// Receive visible waterfall note geometry and replace the plugin's waterfall overlay.
    pub const WATERFALL_OVERLAY: &str = "waterfall.overlay";
    /// Receive pointer presses/releases in the waterfall, including host-computed note hits.
    pub const WATERFALL_INPUT: &str = "waterfall.input";
    /// Contribute declarative buttons to the playing scene top bar.
    pub const UI_TOP_BAR: &str = "ui.top_bar";
    /// Load and save plugin-owned opaque JSON data for the current song.
    pub const STORAGE_SONG_DATA: &str = "storage.song_data";

    pub const ALL: [&str; 6] = [
        SONG_READ,
        PLAYBACK_READ,
        WATERFALL_OVERLAY,
        WATERFALL_INPUT,
        UI_TOP_BAR,
        STORAGE_SONG_DATA,
    ];
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PluginManifest {
    pub format: String,
    pub manifest_version: u32,
    pub id: String,
    pub name: String,
    pub version: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub authors: Vec<String>,
    pub api_version: u32,
    pub wasm: String,
    #[serde(default)]
    pub permissions: Vec<String>,
}

impl PluginManifest {
    pub fn validate(&self) -> Result<(), String> {
        if self.format != PLUGIN_MANIFEST_FORMAT {
            return Err(format!(
                "invalid plugin format {:?}; expected {PLUGIN_MANIFEST_FORMAT:?}",
                self.format
            ));
        }

        if self.manifest_version != PLUGIN_MANIFEST_VERSION {
            return Err(format!(
                "unsupported manifest version {}; expected {PLUGIN_MANIFEST_VERSION}",
                self.manifest_version
            ));
        }

        if !(MIN_PLUGIN_API_VERSION..=PLUGIN_API_VERSION).contains(&self.api_version) {
            return Err(format!(
                "unsupported plugin API version {}; supported versions are {MIN_PLUGIN_API_VERSION} through {PLUGIN_API_VERSION}",
                self.api_version
            ));
        }

        validate_plugin_id(&self.id)?;

        if self.name.trim().is_empty() {
            return Err("plugin name must not be empty".into());
        }

        if self.version.trim().is_empty() {
            return Err("plugin version must not be empty".into());
        }

        if self.wasm.is_empty()
            || self.wasm.contains('/')
            || self.wasm.contains('\\')
            || !self.wasm.ends_with(".wasm")
        {
            return Err(
                "wasm must be a plain .wasm file name in the package root, without directories"
                    .into(),
            );
        }

        validate_permissions(self.api_version, &self.permissions)?;

        Ok(())
    }

    pub fn has_permission(&self, permission: &str) -> bool {
        self.permissions.iter().any(|p| p == permission)
    }
}

fn validate_permissions(api_version: u32, permissions: &[String]) -> Result<(), String> {
    if api_version == 1 && !permissions.is_empty() {
        return Err(
            "plugin API version 1 does not expose host capabilities; permissions must be empty"
                .into(),
        );
    }

    for (index, permission) in permissions.iter().enumerate() {
        if !permissions::ALL.contains(&permission.as_str()) {
            return Err(format!(
                "unknown plugin permission {permission:?}; known permissions are: {}",
                permissions::ALL.join(", ")
            ));
        }

        if permissions[..index].contains(permission) {
            return Err(format!("duplicate plugin permission {permission:?}"));
        }
    }

    Ok(())
}

pub fn validate_plugin_id(id: &str) -> Result<(), String> {
    if !(3..=64).contains(&id.len()) {
        return Err("plugin id must be between 3 and 64 characters".into());
    }

    let mut chars = id.chars();
    let Some(first) = chars.next() else {
        return Err("plugin id must not be empty".into());
    };

    if !first.is_ascii_lowercase() && !first.is_ascii_digit() {
        return Err("plugin id must start with a lowercase ASCII letter or digit".into());
    }

    if !id
        .chars()
        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '.' | '-' | '_'))
    {
        return Err(
            "plugin id may contain only lowercase ASCII letters, digits, dots, hyphens, and underscores"
                .into(),
        );
    }

    Ok(())
}

pub fn validate_ui_id(id: &str) -> Result<(), String> {
    if id.is_empty() || id.len() > MAX_UI_ID_CHARS {
        return Err(format!(
            "UI ids must be between 1 and {MAX_UI_ID_CHARS} characters"
        ));
    }

    if !id
        .chars()
        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '-' | '_'))
    {
        return Err(
            "UI ids may contain only lowercase ASCII letters, digits, hyphens, and underscores"
                .into(),
        );
    }

    Ok(())
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PluginHostInfo {
    pub api_version: u32,
    pub host_name: String,
    pub host_version: String,
    pub plugin_id: String,
    pub plugin_version: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PluginTrack {
    pub track_id: usize,
    pub track_color_id: usize,
    pub note_count: usize,
    pub has_drums: bool,
    pub has_other_than_drums: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PluginNote {
    /// Stable note index within `track_id` for this exact parsed MIDI file.
    pub note_id: u32,
    pub track_id: usize,
    pub track_color_id: usize,
    pub channel: u8,
    pub note: u8,
    pub velocity: u8,
    pub start_ms: f64,
    pub end_ms: f64,
    pub duration_ms: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SongSummary {
    pub name: String,
    /// Host-generated identity used for per-song plugin storage.
    /// For files loaded from disk this is normally `sha256:<content hash>`.
    #[serde(default)]
    pub song_key: String,
    #[serde(default)]
    pub content_hash: Option<String>,
    pub track_count: usize,
    pub note_count: usize,
    pub duration_ms: u64,
    /// Populated only when the plugin has the `song.read` permission.
    #[serde(default)]
    pub tracks: Vec<PluginTrack>,
    /// Populated only when the plugin has the `song.read` permission.
    #[serde(default)]
    pub notes: Vec<PluginNote>,
    /// Opaque plugin-owned JSON string loaded from host-managed per-song storage.
    /// Populated only when the plugin has the `storage.song_data` permission.
    #[serde(default)]
    pub plugin_data: Option<String>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct NoteGeometry {
    /// Logical viewport X coordinate of the rendered note rectangle.
    pub x: f32,
    /// Logical viewport Y coordinate of the rendered note rectangle.
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub center_x: f32,
    /// Y coordinate of the note edge that reaches the keyboard first.
    pub leading_y: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VisibleNote {
    pub note_id: u32,
    pub track_id: usize,
    pub note: u8,
    #[serde(flatten)]
    pub geometry: NoteGeometry,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlaybackFrame {
    pub song_key: String,
    /// Waterfall time in milliseconds, including the configured animation offset.
    pub time_ms: f64,
    /// Player time in milliseconds before removing the lead-in.
    pub player_time_ms: f64,
    pub paused: bool,
    pub finished: bool,
    pub speed_multiplier: f32,
    pub animation_speed: f32,
    pub animation_offset: f32,
    pub viewport_width: f32,
    pub viewport_height: f32,
    pub keyboard_top: f32,
    pub scale_factor: f32,
    /// Visible non-percussion waterfall notes. Populated only for plugins with
    /// the `waterfall.overlay` permission.
    #[serde(default)]
    pub notes: Vec<VisibleNote>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum PluginMouseButton {
    Left,
    Right,
    Middle,
    Back,
    Forward,
    Other,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum PointerPhase {
    Pressed,
    Released,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NoteHit {
    pub note_id: u32,
    pub track_id: usize,
    pub note: u8,
    #[serde(flatten)]
    pub geometry: NoteGeometry,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PointerInput {
    pub song_key: String,
    pub phase: PointerPhase,
    pub button: PluginMouseButton,
    /// Logical viewport coordinates.
    pub x: f32,
    pub y: f32,
    pub time_ms: f64,
    /// Topmost rendered waterfall note under the pointer, if any.
    pub note: Option<NoteHit>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum PluginEvent {
    PluginEnabled,
    SongLoaded { song: SongSummary },
    SongUnloaded { song_key: String },
    PlaybackFrame { frame: PlaybackFrame },
    PointerInput { pointer: PointerInput },
    TopBarButtonClicked { button_id: String },
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PluginCallResponse {
    #[serde(default)]
    pub actions: Vec<PluginAction>,
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum OverlayAlign {
    Start,
    #[default]
    Center,
    End,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum OverlayCommand {
    /// Rounded rectangle in logical viewport coordinates. Colors are RGBA bytes.
    Rect {
        x: f32,
        y: f32,
        width: f32,
        height: f32,
        color: [u8; 4],
        #[serde(default)]
        corner_radius: f32,
    },
    /// Text laid out inside the given logical viewport rectangle. Colors are RGBA bytes.
    Text {
        x: f32,
        y: f32,
        width: f32,
        height: f32,
        text: String,
        font_size: f32,
        color: [u8; 4],
        #[serde(default)]
        horizontal_align: OverlayAlign,
        #[serde(default)]
        vertical_align: OverlayAlign,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum PluginAction {
    Log {
        level: PluginLogLevel,
        message: String,
    },
    ShowStatus {
        message: String,
    },
    /// Atomically replace this plugin's waterfall overlay for subsequent frames.
    /// Rectangles are rendered before text; within each kind, command order is preserved.
    SetOverlay {
        commands: Vec<OverlayCommand>,
    },
    /// Save an opaque JSON-encoded string in plugin-owned storage for the current song.
    SaveSongData {
        data: String,
    },
    RegisterTopBarButton {
        button_id: String,
        label: String,
    },
    UnregisterTopBarButton {
        button_id: String,
    },
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PluginLogLevel {
    Trace,
    Debug,
    Info,
    Warn,
    Error,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn manifest(api_version: u32, permissions: &[&str]) -> PluginManifest {
        PluginManifest {
            format: PLUGIN_MANIFEST_FORMAT.into(),
            manifest_version: PLUGIN_MANIFEST_VERSION,
            id: "neothesia.test-plugin".into(),
            name: "Test".into(),
            version: "0.1.0".into(),
            description: None,
            authors: Vec::new(),
            api_version,
            wasm: "test.wasm".into(),
            permissions: permissions.iter().map(|p| p.to_string()).collect(),
        }
    }

    #[test]
    fn accepts_v1_without_permissions_and_v2_with_known_permissions() {
        assert!(manifest(1, &[]).validate().is_ok());
        assert!(manifest(2, &[]).validate().is_ok());
        assert!(
            manifest(
                2,
                &[
                    permissions::SONG_READ,
                    permissions::PLAYBACK_READ,
                    permissions::WATERFALL_OVERLAY,
                    permissions::WATERFALL_INPUT,
                    permissions::UI_TOP_BAR,
                    permissions::STORAGE_SONG_DATA,
                ],
            )
            .validate()
            .is_ok()
        );
    }

    #[test]
    fn rejects_v1_permissions_unknown_permissions_and_duplicates() {
        assert!(manifest(1, &[permissions::SONG_READ]).validate().is_err());
        assert!(manifest(2, &["filesystem.read"]).validate().is_err());
        assert!(
            manifest(2, &[permissions::SONG_READ, permissions::SONG_READ])
                .validate()
                .is_err()
        );
        assert!(manifest(3, &[]).validate().is_err());
    }

    #[test]
    fn validates_ui_ids() {
        assert!(validate_ui_id("toggle-overlay").is_ok());
        assert!(validate_ui_id("").is_err());
        assert!(validate_ui_id("Toggle Overlay").is_err());
        assert!(validate_ui_id(&"x".repeat(MAX_UI_ID_CHARS + 1)).is_err());
    }
}
