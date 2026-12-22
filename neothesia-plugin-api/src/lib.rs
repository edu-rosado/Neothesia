use serde::{Deserialize, Serialize};

pub const PLUGIN_MANIFEST_FORMAT: &str = "neothesia-plugin";
pub const PLUGIN_MANIFEST_VERSION: u32 = 1;
pub const MIN_PLUGIN_API_VERSION: u32 = 1;
pub const PLUGIN_API_VERSION: u32 = 7;

pub const PLUGIN_INIT_EXPORT: &str = "neothesia_plugin_init";
pub const PLUGIN_SHUTDOWN_EXPORT: &str = "neothesia_plugin_shutdown";
pub const PLUGIN_EVENT_EXPORT: &str = "neothesia_plugin_event";

pub const MAX_WASM_BYTES: u64 = 64 * 1024 * 1024;
pub const MAX_MANIFEST_BYTES: u64 = 1024 * 1024;
pub const MAX_PLUGIN_SONG_DATA_BYTES: usize = 1024 * 1024;
pub const MAX_OVERLAY_COMMANDS: usize = 512;
pub const MAX_OVERLAY_TEXT_CHARS: usize = 1536;
pub const MAX_NOTE_LABEL_OVERRIDES: usize = 512;
pub const MAX_TOP_BAR_BUTTONS_PER_PLUGIN: usize = 4;
pub const MAX_TOP_BAR_BUTTON_LABEL_CHARS: usize = 16;
pub const MAX_UI_ID_CHARS: usize = 64;
pub const MAX_PLUGIN_FILE_BYTES: usize = 2 * 1024 * 1024;
pub const MAX_FILE_EXTENSIONS: usize = 8;
pub const MAX_FILE_EXTENSION_CHARS: usize = 12;
pub const MAX_FILE_FILTER_NAME_CHARS: usize = 64;
pub const MAX_EXPORT_FILE_NAME_CHARS: usize = 128;
pub const MAX_TRACK_BADGES_PER_PLUGIN: usize = 256;
pub const MAX_TRACK_BADGE_LABEL_CHARS: usize = 8;
pub const MAX_SONG_KEY_CHARS: usize = 128;
pub const MAX_CLIPBOARD_TEXT_BYTES: usize = 1024 * 1024;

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
    /// Ask the host to pause playback. This deliberately does not grant resume control.
    pub const PLAYBACK_PAUSE: &str = "playback.pause";
    /// Receive keyboard presses/releases in the playing scene.
    pub const KEYBOARD_INPUT: &str = "keyboard.input";
    /// Ask the host to offer a user-mediated file import dialog and receive the selected text file.
    pub const FILE_IMPORT: &str = "file.import";
    /// Ask the host to offer a user-mediated file export dialog and write plugin-supplied text.
    pub const FILE_EXPORT: &str = "file.export";
    /// Contribute small declarative badges/buttons to track cards in the track-selection page.
    pub const UI_TRACK_BADGES: &str = "ui.track_badges";
    /// Read text from the user's clipboard through explicit host mediation.
    pub const CLIPBOARD_READ: &str = "clipboard.read";
    /// Write text to the user's clipboard through explicit host mediation.
    pub const CLIPBOARD_WRITE: &str = "clipboard.write";

    pub const ALL: [&str; 13] = [
        SONG_READ,
        PLAYBACK_READ,
        WATERFALL_OVERLAY,
        WATERFALL_INPUT,
        UI_TOP_BAR,
        STORAGE_SONG_DATA,
        PLAYBACK_PAUSE,
        KEYBOARD_INPUT,
        FILE_IMPORT,
        FILE_EXPORT,
        UI_TRACK_BADGES,
        CLIPBOARD_READ,
        CLIPBOARD_WRITE,
    ];

    pub fn introduced_in(permission: &str) -> Option<u32> {
        match permission {
            SONG_READ | PLAYBACK_READ | WATERFALL_OVERLAY | WATERFALL_INPUT | UI_TOP_BAR
            | STORAGE_SONG_DATA => Some(2),
            PLAYBACK_PAUSE | KEYBOARD_INPUT | FILE_IMPORT | FILE_EXPORT | UI_TRACK_BADGES => {
                Some(3)
            }
            CLIPBOARD_READ | CLIPBOARD_WRITE => Some(7),
            _ => None,
        }
    }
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
        let Some(introduced_in) = permissions::introduced_in(permission) else {
            return Err(format!(
                "unknown plugin permission {permission:?}; known permissions are: {}",
                permissions::ALL.join(", ")
            ));
        };
        if introduced_in > api_version {
            return Err(format!(
                "plugin permission {permission:?} requires API version {introduced_in} or newer"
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
    /// Exact parsed timing in nanoseconds. Millisecond float fields are retained
    /// for convenience, but annotation/fingerprint formats should prefer these integers.
    pub start_ns: u64,
    pub end_ns: u64,
    pub duration_ns: u64,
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
    #[serde(default)]
    pub waterfall_time_ns: i64,
    /// Topmost rendered waterfall note under the pointer, if any.
    pub note: Option<NoteHit>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct KeyboardInput {
    pub song_key: String,
    pub phase: PointerPhase,
    /// Stable host-normalized key name such as `escape`, `space`, `enter`,
    /// `backspace`, `delete`, `arrow_up`, or lowercase text like `1` or `a`.
    pub key: String,
    /// Text produced by the key when the platform reports it.
    pub text: Option<String>,
    pub shift: bool,
    pub ctrl: bool,
    pub alt: bool,
    pub super_key: bool,
    pub repeat: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScrollInput {
    pub song_key: String,
    /// Logical viewport coordinates of the cursor when the scroll event occurred.
    pub x: f32,
    pub y: f32,
    /// Logical horizontal scroll delta. Positive values mean scroll right.
    pub delta_x: f32,
    /// Logical vertical scroll delta. Positive values mean scroll up, following winit's
    /// wheel convention. Plugins implementing scrollable content normally subtract
    /// this value from their content offset.
    pub delta_y: f32,
    pub time_ms: f64,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum TextPointerPhase {
    Pressed,
    Dragged,
    Released,
}

/// Pointer interaction with a host-hit-tested interactive overlay text command.
/// Coordinates are logical viewport coordinates. `byte_index` is calculated by the
/// host using the real shaped and wrapped text layout, including its current scroll
/// offset, and is always a UTF-8 boundary in that command's source text.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TextPointerInput {
    pub song_key: String,
    pub text_id: String,
    pub phase: TextPointerPhase,
    pub x: f32,
    pub y: f32,
    pub byte_index: usize,
    pub time_ms: f64,
    pub shift: bool,
    pub ctrl: bool,
    pub alt: bool,
    pub super_key: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum PluginClipboardResult {
    Loaded { content: String },
    Failed { message: String },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum PluginImportResult {
    Loaded { content: String },
    Canceled,
    Failed { message: String },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum PluginExportResult {
    Saved,
    Canceled,
    Failed { message: String },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum PluginEvent {
    PluginEnabled,
    /// A song is selected in the menu, before playback necessarily starts.
    /// API v3 and newer only.
    SongSelected {
        song: SongSummary,
    },
    SongLoaded {
        song: SongSummary,
    },
    SongUnloaded {
        song_key: String,
    },
    PlaybackFrame {
        frame: PlaybackFrame,
    },
    PointerInput {
        pointer: PointerInput,
    },
    KeyboardInput {
        input: KeyboardInput,
    },
    /// Mouse-wheel or precision-touchpad scrolling in the waterfall area. API v6
    /// and newer; plugins need only the existing waterfall.input permission.
    ScrollInput {
        input: ScrollInput,
    },
    /// Press, drag, or release over an overlay text command that declared `text_id`.
    /// API v7 and newer; routed only to the plugin owning that overlay command.
    TextPointerInput {
        input: TextPointerInput,
    },
    /// Result of a clipboard read requested with `RequestClipboardText`.
    /// API v7 and newer; routed only to the requesting plugin.
    ClipboardTextFinished {
        request_id: String,
        result: PluginClipboardResult,
    },
    FileImportFinished {
        request_id: String,
        result: PluginImportResult,
    },
    FileExportFinished {
        request_id: String,
        result: PluginExportResult,
    },
    TopBarButtonClicked {
        button_id: String,
    },
    TrackBadgeClicked {
        song_key: String,
        track_id: usize,
        badge_id: String,
    },
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PluginCallResponse {
    #[serde(default)]
    pub actions: Vec<PluginAction>,
    /// Set while handling an input event to prevent Neothesia's built-in handlers
    /// from also processing that same event. Ignored for non-input events.
    #[serde(default)]
    pub consume_input: bool,
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum OverlayAlign {
    Start,
    #[default]
    Center,
    End,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct OverlayCaret {
    /// Byte index into the accompanying text. It must be a UTF-8 character boundary.
    /// Newlines are interpreted as logical line separators when the host positions the caret.
    pub byte_index: usize,
    /// RGBA color used for the thin blinking caret.
    pub color: [u8; 4],
    /// When true, API v7 adjusts the effective vertical scroll offset using the real
    /// shaped layout so the caret is visible immediately. Plugins normally set this
    /// while editing or moving the caret, and clear it while the user intentionally
    /// scrolls away from the caret. Older hosts ignore this serde-defaulted field.
    #[serde(default)]
    pub follow: bool,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct OverlaySelection {
    /// Byte index of one selection end in the accompanying text.
    pub start: usize,
    /// Byte index of the other selection end in the accompanying text.
    pub end: usize,
    /// RGBA color used for the exact shaped selection highlight.
    pub color: [u8; 4],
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
        #[serde(default)]
        wrap: bool,
        /// Vertical content offset in logical pixels, applied before clipping to this
        /// command's rectangle. API v6 clamps the effective offset to the shaped
        /// content height. This enables scrollable multiline text without changing
        /// the clipping rectangle.
        #[serde(default)]
        scroll_y: f32,
        /// Optional host-rendered selection highlight. API v7 calculates highlight
        /// spans from the real shaped, wrapped layout instead of requiring plugins
        /// to approximate glyph geometry.
        #[serde(default)]
        selection: Option<OverlaySelection>,
        /// Optional host-rendered text-editing caret. API v5 renders this as a thin
        /// blinking vertical line at the correct shaped and wrapped text position.
        #[serde(default)]
        caret: Option<OverlayCaret>,
        /// Optional stable interactive text identifier. API v7 uses this to route
        /// exact press/drag/release hit positions to the owning plugin. It must be
        /// unique among this plugin's currently visible interactive text commands.
        #[serde(default)]
        text_id: Option<String>,
    },
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct NoteLabelOverride {
    pub track_id: usize,
    pub note_id: u32,
    /// Logical vertical space occupied at the note head by plugin-rendered content.
    /// The host uses this to move or omit built-in note-name labels so they do not
    /// collide with higher-priority plugin labels such as finger numbers.
    pub height: f32,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum PluginIcon {
    Fingerprint,
    ChatSquareText,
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
    /// Atomically replace this plugin's ordinary waterfall overlay for subsequent frames.
    /// Rectangles are rendered before text; within each kind, command order is preserved.
    SetOverlay {
        commands: Vec<OverlayCommand>,
    },
    /// Atomically replace this plugin's temporary waterfall UI overlay. API v5 renders
    /// this plane after all ordinary overlays, allowing plugin menus and popups to cover
    /// note annotations from other plugins. Use it only for interactive chrome such as
    /// menus, dialogs, popups, and editing controls.
    SetUiOverlay {
        commands: Vec<OverlayCommand>,
    },
    /// Declare which visible note heads are occupied by plugin-rendered labels.
    /// This is normally updated together with SetOverlay. Entries for notes that
    /// are not visible or annotated are harmless and ignored by the host.
    SetNoteLabelOverrides {
        notes: Vec<NoteLabelOverride>,
    },
    /// Save an opaque JSON-encoded string in plugin-owned storage for the current song.
    SaveSongData {
        data: String,
    },
    RegisterTopBarButton {
        button_id: String,
        label: String,
        #[serde(default)]
        icon: Option<PluginIcon>,
    },
    UnregisterTopBarButton {
        button_id: String,
    },
    /// Keep the playing-scene top bar expanded while a plugin-owned menu or
    /// dialog anchored beneath it is open. Plugins must set this back to false;
    /// the host also clears it whenever the plugin stops or the song is unloaded.
    SetTopBarExpanded {
        expanded: bool,
    },
    /// Ask the host to pause playback. There is intentionally no resume action.
    PausePlayback,
    /// Ask the host to show a user-mediated import dialog for a text file.
    RequestImport {
        request_id: String,
        filter_name: String,
        extensions: Vec<String>,
    },
    /// Ask the host to show a user-mediated save dialog and write UTF-8 text.
    RequestExport {
        request_id: String,
        suggested_file_name: String,
        data: String,
    },
    /// Add or replace a small plugin badge/button on one track card.
    SetTrackBadge {
        song_key: String,
        track_id: usize,
        badge_id: String,
        label: String,
        color: [u8; 3],
    },
    /// Remove all track badges owned by this plugin.
    ClearTrackBadges,
    /// Write text to the user's clipboard. The write is fire-and-forget; clipboard
    /// ownership is a user-visible host operation and does not produce a result event.
    SetClipboardText {
        text: String,
    },
    /// Ask the host to read the current clipboard text. The asynchronous result is
    /// delivered as `ClipboardTextFinished` to the requesting plugin only.
    RequestClipboardText {
        request_id: String,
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
    fn accepts_v1_without_permissions_and_v2_or_newer_with_known_permissions() {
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
        assert!(
            manifest(
                3,
                &[
                    permissions::PLAYBACK_PAUSE,
                    permissions::KEYBOARD_INPUT,
                    permissions::FILE_IMPORT,
                    permissions::FILE_EXPORT,
                    permissions::UI_TRACK_BADGES,
                ],
            )
            .validate()
            .is_ok()
        );
        assert!(manifest(7, &permissions::ALL).validate().is_ok());
        assert!(
            manifest(PLUGIN_API_VERSION, &permissions::ALL)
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
        assert!(
            manifest(2, &[permissions::KEYBOARD_INPUT])
                .validate()
                .is_err()
        );
        assert!(
            manifest(6, &[permissions::CLIPBOARD_READ])
                .validate()
                .is_err()
        );
        assert!(manifest(PLUGIN_API_VERSION + 1, &[]).validate().is_err());
    }

    #[test]
    fn validates_ui_ids() {
        assert!(validate_ui_id("toggle-overlay").is_ok());
        assert!(validate_ui_id("").is_err());
        assert!(validate_ui_id("Toggle Overlay").is_err());
        assert!(validate_ui_id(&"x".repeat(MAX_UI_ID_CHARS + 1)).is_err());
    }
}
