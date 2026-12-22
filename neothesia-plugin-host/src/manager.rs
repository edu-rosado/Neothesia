use std::{
    collections::{BTreeSet, VecDeque},
    fs,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result};
use neothesia_plugin_api::{
    MAX_CLIPBOARD_TEXT_BYTES, MAX_EXPORT_FILE_NAME_CHARS, MAX_FILE_EXTENSION_CHARS,
    MAX_FILE_EXTENSIONS, MAX_FILE_FILTER_NAME_CHARS, MAX_NOTE_LABEL_OVERRIDES,
    MAX_OVERLAY_COMMANDS, MAX_OVERLAY_TEXT_CHARS, MAX_PLUGIN_FILE_BYTES, MAX_SONG_KEY_CHARS,
    MAX_TOP_BAR_BUTTON_LABEL_CHARS, MAX_TOP_BAR_BUTTONS_PER_PLUGIN, MAX_TRACK_BADGE_LABEL_CHARS,
    MAX_TRACK_BADGES_PER_PLUGIN, OverlayCommand, PluginAction, PluginEvent, PluginIcon,
    PluginLogLevel, PluginManifest, permissions, validate_ui_id,
};
use serde::{Deserialize, Serialize};

use crate::{runtime::PluginRuntime, storage};

const MAX_STATUS_MESSAGES: usize = 20;

#[derive(Debug, Clone)]
pub struct PluginInfo {
    pub id: String,
    pub name: String,
    pub version: String,
    pub description: Option<String>,
    pub api_version: u32,
    pub permissions: Vec<String>,
    pub enabled: bool,
    pub status: PluginStatus,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PluginStatus {
    Active,
    Inactive,
    Error(String),
}

impl PluginStatus {
    pub fn label(&self) -> String {
        match self {
            Self::Active => "Active".into(),
            Self::Inactive => "Inactive".into(),
            Self::Error(err) => format!("Error: {err}"),
        }
    }
}

#[derive(Debug, Clone)]
pub struct PluginTopBarButton {
    pub plugin_id: String,
    pub button_id: String,
    pub label: String,
    pub icon: Option<PluginIcon>,
}

#[derive(Debug, Clone)]
pub struct PluginTrackBadge {
    pub plugin_id: String,
    pub song_key: String,
    pub track_id: usize,
    pub badge_id: String,
    pub label: String,
    pub color: [u8; 3],
}

#[derive(Debug, Clone)]
pub enum PluginHostRequest {
    PausePlayback {
        plugin_id: String,
    },
    ImportFile {
        plugin_id: String,
        request_id: String,
        filter_name: String,
        extensions: Vec<String>,
    },
    ExportFile {
        plugin_id: String,
        request_id: String,
        suggested_file_name: String,
        data: String,
    },
    WriteClipboardText {
        plugin_id: String,
        text: String,
    },
    ReadClipboardText {
        plugin_id: String,
        request_id: String,
    },
}

#[derive(Debug, Clone)]
struct RegisteredTrackBadge {
    song_key: String,
    track_id: usize,
    badge_id: String,
    label: String,
    color: [u8; 3],
}

#[derive(Debug, Clone)]
struct RegisteredTopBarButton {
    button_id: String,
    label: String,
    icon: Option<PluginIcon>,
}

struct PluginEntry {
    manifest: PluginManifest,
    install_dir: PathBuf,
    enabled: bool,
    runtime: Option<PluginRuntime>,
    error: Option<String>,
    overlay: Vec<OverlayCommand>,
    ui_overlay: Vec<OverlayCommand>,
    note_label_overrides: Vec<neothesia_plugin_api::NoteLabelOverride>,
    top_bar_buttons: Vec<RegisteredTopBarButton>,
    top_bar_expanded: bool,
    track_badges: Vec<RegisteredTrackBadge>,
}

impl PluginEntry {
    fn status(&self) -> PluginStatus {
        if let Some(err) = &self.error {
            PluginStatus::Error(err.clone())
        } else if self.runtime.is_some() {
            PluginStatus::Active
        } else {
            PluginStatus::Inactive
        }
    }

    fn active(&self) -> bool {
        self.runtime.is_some()
    }

    fn has_permission(&self, permission: &str) -> bool {
        self.manifest.has_permission(permission)
    }
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct ActivationState {
    #[serde(default)]
    enabled: BTreeSet<String>,
}

pub struct PluginManager {
    plugins_dir: Option<PathBuf>,
    state_path: Option<PathBuf>,
    song_data_dir: Option<PathBuf>,
    host_version: String,
    plugins: Vec<PluginEntry>,
    enabled_ids: BTreeSet<String>,
    scan_errors: Vec<String>,
    status_messages: VecDeque<String>,
    current_song_key: Option<String>,
    host_requests: Vec<PluginHostRequest>,
}

impl PluginManager {
    pub fn new(plugins_dir: Option<PathBuf>, host_version: impl Into<String>) -> Self {
        let state_path = plugins_dir
            .as_ref()
            .and_then(|dir| dir.parent())
            .map(|data_dir| data_dir.join("plugins.json"));
        let song_data_dir = plugins_dir.as_ref().map(|dir| storage::song_data_root(dir));

        let mut manager = Self {
            plugins_dir,
            state_path,
            song_data_dir,
            host_version: host_version.into(),
            plugins: Vec::new(),
            enabled_ids: BTreeSet::new(),
            scan_errors: Vec::new(),
            status_messages: VecDeque::new(),
            current_song_key: None,
            host_requests: Vec::new(),
        };

        manager.enabled_ids = manager.load_activation_state();
        manager.scan();
        manager
    }

    pub fn unavailable(host_version: impl Into<String>) -> Self {
        Self::new(None, host_version)
    }

    pub fn plugins_dir(&self) -> Option<&PathBuf> {
        self.plugins_dir.as_ref()
    }

    pub fn song_data_dir(&self) -> Option<&PathBuf> {
        self.song_data_dir.as_ref()
    }

    pub fn storage_available(&self) -> bool {
        self.plugins_dir.is_some()
    }

    pub fn plugins(&self) -> Vec<PluginInfo> {
        self.plugins
            .iter()
            .map(|entry| PluginInfo {
                id: entry.manifest.id.clone(),
                name: entry.manifest.name.clone(),
                version: entry.manifest.version.clone(),
                description: entry.manifest.description.clone(),
                api_version: entry.manifest.api_version,
                permissions: entry.manifest.permissions.clone(),
                enabled: entry.enabled,
                status: entry.status(),
            })
            .collect()
    }

    pub fn scan_errors(&self) -> &[String] {
        &self.scan_errors
    }

    pub fn latest_status(&self) -> Option<&str> {
        self.status_messages.back().map(String::as_str)
    }

    pub fn wants_playback_frames(&self) -> bool {
        self.plugins.iter().any(|entry| {
            entry.active()
                && (entry.has_permission(permissions::PLAYBACK_READ)
                    || entry.has_permission(permissions::WATERFALL_OVERLAY))
        })
    }

    pub fn wants_pointer_input(&self) -> bool {
        self.plugins
            .iter()
            .any(|entry| entry.active() && entry.has_permission(permissions::WATERFALL_INPUT))
    }

    pub fn wants_keyboard_input(&self) -> bool {
        self.plugins
            .iter()
            .any(|entry| entry.active() && entry.has_permission(permissions::KEYBOARD_INPUT))
    }

    pub fn wants_top_bar_expanded(&self) -> bool {
        self.plugins
            .iter()
            .any(|entry| entry.active() && entry.top_bar_expanded)
    }

    /// Current ordinary waterfall overlay commands in deterministic plugin order.
    /// Rectangles and text retain their relative order within their own kinds;
    /// the renderer intentionally draws rectangles below text within a plane.
    pub fn overlay_commands(&self) -> Vec<OverlayCommand> {
        self.plugins
            .iter()
            .filter(|entry| entry.active() && entry.has_permission(permissions::WATERFALL_OVERLAY))
            .flat_map(|entry| entry.overlay.iter().cloned())
            .collect()
    }

    /// Current high-priority waterfall UI commands in deterministic plugin order.
    /// This plane is rendered after all ordinary overlays from all plugins.
    pub fn ui_overlay_commands(&self) -> Vec<OverlayCommand> {
        self.plugins
            .iter()
            .filter(|entry| entry.active() && entry.has_permission(permissions::WATERFALL_OVERLAY))
            .flat_map(|entry| entry.ui_overlay.iter().cloned())
            .collect()
    }

    /// Ordinary waterfall overlay commands grouped by owning plugin, in the same
    /// deterministic order used by `overlay_commands`.
    pub fn overlay_commands_by_plugin(&self) -> Vec<(&str, &[OverlayCommand])> {
        self.plugins
            .iter()
            .filter(|entry| entry.active() && entry.has_permission(permissions::WATERFALL_OVERLAY))
            .map(|entry| (entry.manifest.id.as_str(), entry.overlay.as_slice()))
            .collect()
    }

    /// High-priority waterfall UI commands grouped by owning plugin, in the same
    /// deterministic order used by `ui_overlay_commands`.
    pub fn ui_overlay_commands_by_plugin(&self) -> Vec<(&str, &[OverlayCommand])> {
        self.plugins
            .iter()
            .filter(|entry| entry.active() && entry.has_permission(permissions::WATERFALL_OVERLAY))
            .map(|entry| (entry.manifest.id.as_str(), entry.ui_overlay.as_slice()))
            .collect()
    }

    pub fn note_label_overrides(&self) -> std::collections::BTreeMap<(usize, u32), f32> {
        self.plugins
            .iter()
            .filter(|entry| entry.active() && entry.has_permission(permissions::WATERFALL_OVERLAY))
            .flat_map(|entry| entry.note_label_overrides.iter().copied())
            .map(|entry| ((entry.track_id, entry.note_id), entry.height))
            .collect()
    }

    pub fn top_bar_buttons(&self) -> Vec<PluginTopBarButton> {
        self.plugins
            .iter()
            .filter(|entry| entry.active() && entry.has_permission(permissions::UI_TOP_BAR))
            .flat_map(|entry| {
                entry
                    .top_bar_buttons
                    .iter()
                    .map(|button| PluginTopBarButton {
                        plugin_id: entry.manifest.id.clone(),
                        button_id: button.button_id.clone(),
                        label: button.label.clone(),
                        icon: button.icon,
                    })
            })
            .collect()
    }

    pub fn track_badges(&self, song_key: &str, track_id: usize) -> Vec<PluginTrackBadge> {
        self.plugins
            .iter()
            .filter(|entry| entry.active() && entry.has_permission(permissions::UI_TRACK_BADGES))
            .flat_map(|entry| {
                entry
                    .track_badges
                    .iter()
                    .filter(|badge| badge.song_key == song_key && badge.track_id == track_id)
                    .map(|badge| PluginTrackBadge {
                        plugin_id: entry.manifest.id.clone(),
                        song_key: badge.song_key.clone(),
                        track_id: badge.track_id,
                        badge_id: badge.badge_id.clone(),
                        label: badge.label.clone(),
                        color: badge.color,
                    })
            })
            .collect()
    }

    pub fn take_host_requests(&mut self) -> Vec<PluginHostRequest> {
        std::mem::take(&mut self.host_requests)
    }

    pub fn load_song_data(&self, plugin_id: &str, song_key: &str) -> Result<Option<String>> {
        let root = self
            .song_data_dir
            .as_ref()
            .context("plugin song-data storage is unavailable")?;
        storage::load_song_data(root, plugin_id, song_key)
    }

    pub fn export_song_data(
        &self,
        plugin_id: &str,
        song_key: &str,
        destination: &Path,
    ) -> Result<()> {
        let root = self
            .song_data_dir
            .as_ref()
            .context("plugin song-data storage is unavailable")?;
        storage::export_song_data(root, plugin_id, song_key, destination)
    }

    /// Import plugin-owned song data, replacing the internally stored value for
    /// this exact plugin and song identity.
    pub fn import_song_data(&self, plugin_id: &str, song_key: &str, source: &Path) -> Result<()> {
        let root = self
            .song_data_dir
            .as_ref()
            .context("plugin song-data storage is unavailable")?;
        storage::import_song_data(root, plugin_id, song_key, source)
    }

    pub fn scan(&mut self) {
        self.shutdown_all();
        self.plugins.clear();
        self.scan_errors.clear();

        let Some(plugins_dir) = self.plugins_dir.clone() else {
            self.scan_errors
                .push("plugin storage is unavailable on this system".into());
            return;
        };

        if !plugins_dir.exists()
            && let Err(err) = fs::create_dir_all(&plugins_dir)
        {
            self.scan_errors.push(format!(
                "failed to create plugins directory {}: {err}",
                plugins_dir.display()
            ));
            return;
        }

        let entries = match fs::read_dir(&plugins_dir) {
            Ok(entries) => entries,
            Err(err) => {
                self.scan_errors.push(format!(
                    "failed to scan plugins directory {}: {err}",
                    plugins_dir.display()
                ));
                return;
            }
        };

        let mut plugin_dirs = entries
            .filter_map(Result::ok)
            .map(|entry| entry.path())
            .filter(|path| path.is_dir())
            .filter(|path| !is_hidden_or_temporary(path))
            .collect::<Vec<_>>();
        plugin_dirs.sort();

        let mut discovered = Vec::new();
        let mut seen_ids = BTreeSet::new();

        for install_dir in plugin_dirs {
            let manifest_path = install_dir.join("plugin.json");
            match load_manifest(&manifest_path) {
                Ok(manifest) => {
                    let directory_name = install_dir.file_name().and_then(|name| name.to_str());
                    if directory_name != Some(manifest.id.as_str()) {
                        self.scan_errors.push(format!(
                            "{}: plugin id {:?} must match its directory name {:?}",
                            manifest_path.display(),
                            manifest.id,
                            directory_name.unwrap_or_default()
                        ));
                        continue;
                    }

                    if !seen_ids.insert(manifest.id.clone()) {
                        self.scan_errors.push(format!(
                            "{}: duplicate plugin id {:?}",
                            manifest_path.display(),
                            manifest.id
                        ));
                        continue;
                    }

                    let enabled = self.enabled_ids.contains(&manifest.id);
                    discovered.push(PluginEntry {
                        manifest,
                        install_dir,
                        enabled,
                        runtime: None,
                        error: None,
                        overlay: Vec::new(),
                        ui_overlay: Vec::new(),
                        note_label_overrides: Vec::new(),
                        top_bar_buttons: Vec::new(),
                        top_bar_expanded: false,
                        track_badges: Vec::new(),
                    });
                }
                Err(err) => self
                    .scan_errors
                    .push(format!("{}: {err:#}", manifest_path.display())),
            }
        }

        self.plugins = discovered;

        for index in 0..self.plugins.len() {
            if self.plugins[index].enabled {
                self.start_plugin_at(index);
            }
        }
    }

    pub fn uninstall(&mut self, plugin_id: &str) -> Result<()> {
        let Some(index) = self
            .plugins
            .iter()
            .position(|entry| entry.manifest.id == plugin_id)
        else {
            anyhow::bail!("plugin {plugin_id} is not installed");
        };

        self.stop_plugin_at(index);

        let install_dir = self.plugins[index].install_dir.clone();
        let plugins_dir = self
            .plugins_dir
            .as_ref()
            .context("plugin storage is unavailable")?;

        anyhow::ensure!(
            install_dir.parent() == Some(plugins_dir.as_path())
                && install_dir.file_name().and_then(|name| name.to_str()) == Some(plugin_id),
            "refusing to remove unexpected plugin path {}",
            install_dir.display()
        );

        let metadata = fs::symlink_metadata(&install_dir).with_context(|| {
            format!(
                "failed to inspect plugin directory {}",
                install_dir.display()
            )
        })?;
        anyhow::ensure!(
            metadata.is_dir(),
            "refusing to remove non-directory plugin path {}",
            install_dir.display()
        );

        fs::remove_dir_all(&install_dir).with_context(|| {
            format!(
                "failed to remove plugin directory {}",
                install_dir.display()
            )
        })?;

        // Per-song data is intentionally retained outside the plugin installation
        // directory. Removing a plugin binary must not silently destroy user annotations.

        self.enabled_ids.remove(plugin_id);
        self.plugins.remove(index);
        self.save_activation_state()
            .context("failed to persist plugin activation state")?;

        Ok(())
    }

    pub fn set_enabled(&mut self, plugin_id: &str, enabled: bool) -> Result<()> {
        let Some(index) = self
            .plugins
            .iter()
            .position(|entry| entry.manifest.id == plugin_id)
        else {
            anyhow::bail!("plugin {plugin_id} is not installed");
        };

        if self.plugins[index].enabled == enabled {
            return Ok(());
        }

        self.plugins[index].enabled = enabled;

        if enabled {
            self.enabled_ids.insert(plugin_id.into());
            self.start_plugin_at(index);
        } else {
            self.stop_plugin_at(index);
            self.enabled_ids.remove(plugin_id);
        }

        self.save_activation_state()
            .context("failed to persist plugin activation state")?;

        Ok(())
    }

    /// Dispatch an event to all active plugins. Returns true when at least one
    /// plugin explicitly consumed the event; consumption is meaningful only for
    /// input events.
    pub fn dispatch_event(&mut self, event: &PluginEvent) -> bool {
        if let PluginEvent::SongLoaded { song } | PluginEvent::SongSelected { song } = event {
            self.current_song_key = (!song.song_key.is_empty()).then(|| song.song_key.clone());
        }

        if matches!(
            event,
            PluginEvent::SongLoaded { .. } | PluginEvent::SongUnloaded { .. }
        ) {
            // Waterfall overlays contain song- and time-dependent geometry. Never
            // carry an overlay produced for one song into another song merely
            // because a plugin does not explicitly clear it. Top-bar expansion is
            // likewise transient plugin UI state rather than a persistent preference.
            for entry in &mut self.plugins {
                entry.overlay.clear();
                entry.ui_overlay.clear();
                entry.note_label_overrides.clear();
                entry.top_bar_expanded = false;
            }
        }

        let mut consumed = false;
        for index in 0..self.plugins.len() {
            consumed |= self.dispatch_to_index(index, event);
        }

        // Plugins may still save data while handling SongUnloaded itself. After
        // that event has been delivered there is no current playback song. A
        // subsequent SongSelected event will establish menu-selection context again.
        if matches!(event, PluginEvent::SongUnloaded { .. }) {
            self.current_song_key = None;
        }

        consumed
    }

    /// Dispatch an event to one plugin. Returns true when it explicitly consumed
    /// the event; consumption is meaningful only for input events.
    pub fn dispatch_event_to(&mut self, plugin_id: &str, event: &PluginEvent) -> bool {
        let Some(index) = self
            .plugins
            .iter()
            .position(|entry| entry.manifest.id == plugin_id)
        else {
            log::warn!("ignoring event for unknown plugin {plugin_id}");
            return false;
        };
        self.dispatch_to_index(index, event)
    }

    fn dispatch_to_index(&mut self, index: usize, event: &PluginEvent) -> bool {
        if self.plugins[index].runtime.is_none() {
            return false;
        }

        let prepared_event = {
            let entry = &self.plugins[index];
            self.prepare_event(event, entry)
        };
        let Some(prepared_event) = prepared_event else {
            return false;
        };

        let result = {
            let entry = &mut self.plugins[index];
            entry
                .runtime
                .as_mut()
                .expect("checked above")
                .event(&prepared_event)
        };

        let plugin_id = self.plugins[index].manifest.id.clone();
        match result {
            Ok(response) => {
                let actions_valid = self.process_actions(&plugin_id, response.actions);
                actions_valid
                    && response.consume_input
                    && matches!(
                        prepared_event,
                        PluginEvent::PointerInput { .. }
                            | PluginEvent::KeyboardInput { .. }
                            | PluginEvent::ScrollInput { .. }
                            | PluginEvent::TextPointerInput { .. }
                    )
            }
            Err(err) => {
                let message = format!("plugin event handling failed: {err:#}");
                self.disable_plugin_at(index, message);
                false
            }
        }
    }

    fn prepare_event(&self, event: &PluginEvent, entry: &PluginEntry) -> Option<PluginEvent> {
        match event {
            PluginEvent::PluginEnabled => Some(event.clone()),
            PluginEvent::SongLoaded { song } | PluginEvent::SongSelected { song } => {
                let selected = matches!(event, PluginEvent::SongSelected { .. });
                if selected && entry.manifest.api_version < 3 {
                    return None;
                }

                let mut song = song.clone();

                if !entry.has_permission(permissions::SONG_READ) {
                    song.tracks.clear();
                    song.notes.clear();
                }

                song.plugin_data = if entry.has_permission(permissions::STORAGE_SONG_DATA) {
                    match self.load_song_data(&entry.manifest.id, &song.song_key) {
                        Ok(data) => data,
                        Err(err) => {
                            log::warn!(
                                "failed to load song data for plugin {}: {err:#}",
                                entry.manifest.id
                            );
                            None
                        }
                    }
                } else {
                    None
                };

                Some(if selected {
                    PluginEvent::SongSelected { song }
                } else {
                    PluginEvent::SongLoaded { song }
                })
            }
            PluginEvent::SongUnloaded { .. } => {
                // API v1 plugins do not know this variant and must never receive it.
                (entry.manifest.api_version >= 2).then(|| event.clone())
            }
            PluginEvent::PlaybackFrame { frame } => {
                if !entry.has_permission(permissions::PLAYBACK_READ)
                    && !entry.has_permission(permissions::WATERFALL_OVERLAY)
                {
                    return None;
                }

                let mut frame = frame.clone();
                if !entry.has_permission(permissions::WATERFALL_OVERLAY) {
                    frame.notes.clear();
                }
                Some(PluginEvent::PlaybackFrame { frame })
            }
            PluginEvent::PointerInput { .. } => entry
                .has_permission(permissions::WATERFALL_INPUT)
                .then(|| event.clone()),
            PluginEvent::KeyboardInput { .. } => entry
                .has_permission(permissions::KEYBOARD_INPUT)
                .then(|| event.clone()),
            PluginEvent::ScrollInput { .. } => (entry.manifest.api_version >= 6
                && entry.has_permission(permissions::WATERFALL_INPUT))
            .then(|| event.clone()),
            PluginEvent::TextPointerInput { .. } => (entry.manifest.api_version >= 7
                && entry.has_permission(permissions::WATERFALL_INPUT))
            .then(|| event.clone()),
            PluginEvent::ClipboardTextFinished { .. } => (entry.manifest.api_version >= 7
                && entry.has_permission(permissions::CLIPBOARD_READ))
            .then(|| event.clone()),
            PluginEvent::FileImportFinished { .. } => entry
                .has_permission(permissions::FILE_IMPORT)
                .then(|| event.clone()),
            PluginEvent::FileExportFinished { .. } => entry
                .has_permission(permissions::FILE_EXPORT)
                .then(|| event.clone()),
            PluginEvent::TopBarButtonClicked { button_id } => entry
                .top_bar_buttons
                .iter()
                .any(|button| button.button_id == *button_id)
                .then(|| event.clone()),
            PluginEvent::TrackBadgeClicked {
                song_key,
                track_id,
                badge_id,
            } => entry
                .track_badges
                .iter()
                .any(|badge| {
                    badge.song_key == *song_key
                        && badge.track_id == *track_id
                        && badge.badge_id == *badge_id
                })
                .then(|| event.clone()),
        }
    }

    pub fn shutdown_all(&mut self) {
        for index in 0..self.plugins.len() {
            self.stop_plugin_at(index);
        }
    }

    fn start_plugin_at(&mut self, index: usize) {
        let (manifest, wasm_path) = {
            let entry = &self.plugins[index];
            (
                entry.manifest.clone(),
                entry.install_dir.join(&entry.manifest.wasm),
            )
        };

        self.plugins[index].error = None;
        self.plugins[index].runtime = None;
        self.plugins[index].overlay.clear();
        self.plugins[index].ui_overlay.clear();
        self.plugins[index].note_label_overrides.clear();
        self.plugins[index].top_bar_buttons.clear();
        self.plugins[index].top_bar_expanded = false;
        self.plugins[index].track_badges.clear();

        match PluginRuntime::start(&manifest, &wasm_path, &self.host_version) {
            Ok((runtime, actions)) => {
                self.plugins[index].runtime = Some(runtime);
                self.process_actions(&manifest.id, actions);
            }
            Err(err) => {
                let message = format!("{err:#}");
                log::warn!("failed to start plugin {}: {message}", manifest.id);
                self.plugins[index].error = Some(message);
            }
        }
    }

    fn stop_plugin_at(&mut self, index: usize) {
        // Dropping the runtime invokes the plugin's optional shutdown export.
        self.plugins[index].runtime = None;
        self.plugins[index].overlay.clear();
        self.plugins[index].ui_overlay.clear();
        self.plugins[index].note_label_overrides.clear();
        self.plugins[index].top_bar_buttons.clear();
        self.plugins[index].top_bar_expanded = false;
        self.plugins[index].track_badges.clear();
    }

    fn disable_plugin_at(&mut self, index: usize, message: String) {
        log::warn!(
            "disabling plugin {} for this session: {message}",
            self.plugins[index].manifest.id
        );
        self.plugins[index].error = Some(message);
        self.plugins[index].runtime = None;
        self.plugins[index].overlay.clear();
        self.plugins[index].ui_overlay.clear();
        self.plugins[index].note_label_overrides.clear();
        self.plugins[index].top_bar_buttons.clear();
        self.plugins[index].top_bar_expanded = false;
        self.plugins[index].track_badges.clear();
    }

    fn process_actions(&mut self, plugin_id: &str, actions: Vec<PluginAction>) -> bool {
        let Some(index) = self
            .plugins
            .iter()
            .position(|entry| entry.manifest.id == plugin_id)
        else {
            return false;
        };

        for action in actions {
            if let Err(reason) = validate_action(&self.plugins[index], &action) {
                self.disable_plugin_at(index, format!("capability violation: {reason}"));
                return false;
            }

            match action {
                PluginAction::Log { level, message } => {
                    let message = format!("plugin {plugin_id}: {message}");
                    match level {
                        PluginLogLevel::Trace => log::trace!("{message}"),
                        PluginLogLevel::Debug => log::debug!("{message}"),
                        PluginLogLevel::Info => log::info!("{message}"),
                        PluginLogLevel::Warn => log::warn!("{message}"),
                        PluginLogLevel::Error => log::error!("{message}"),
                    }
                }
                PluginAction::ShowStatus { message } => {
                    self.push_status_message(format!("{plugin_id}: {message}"));
                }
                PluginAction::SetOverlay { commands } => {
                    self.plugins[index].overlay = commands;
                }
                PluginAction::SetUiOverlay { commands } => {
                    self.plugins[index].ui_overlay = commands;
                }
                PluginAction::SetNoteLabelOverrides { notes } => {
                    self.plugins[index].note_label_overrides = notes;
                }
                PluginAction::SaveSongData { data } => {
                    let Some(song_key) = self.current_song_key.clone() else {
                        log::warn!(
                            "plugin {plugin_id} tried to save song data before a song was loaded"
                        );
                        continue;
                    };
                    let Some(root) = self.song_data_dir.clone() else {
                        log::warn!(
                            "plugin {plugin_id} tried to save song data, but storage is unavailable"
                        );
                        continue;
                    };

                    if let Err(err) =
                        storage::save_song_data(root.as_path(), plugin_id, &song_key, &data)
                    {
                        log::warn!("failed to save song data for plugin {plugin_id}: {err:#}");
                        self.push_status_message(format!("{plugin_id}: failed to save song data"));
                    }
                }
                PluginAction::RegisterTopBarButton {
                    button_id,
                    label,
                    icon,
                } => {
                    if let Some(existing) = self.plugins[index]
                        .top_bar_buttons
                        .iter_mut()
                        .find(|button| button.button_id == button_id)
                    {
                        existing.label = label;
                        existing.icon = icon;
                    } else {
                        self.plugins[index]
                            .top_bar_buttons
                            .push(RegisteredTopBarButton {
                                button_id,
                                label,
                                icon,
                            });
                    }
                }
                PluginAction::UnregisterTopBarButton { button_id } => {
                    self.plugins[index]
                        .top_bar_buttons
                        .retain(|button| button.button_id != button_id);
                }
                PluginAction::SetTopBarExpanded { expanded } => {
                    self.plugins[index].top_bar_expanded = expanded;
                }
                PluginAction::PausePlayback => {
                    self.host_requests.push(PluginHostRequest::PausePlayback {
                        plugin_id: plugin_id.into(),
                    });
                }
                PluginAction::RequestImport {
                    request_id,
                    filter_name,
                    extensions,
                } => {
                    self.host_requests.push(PluginHostRequest::ImportFile {
                        plugin_id: plugin_id.into(),
                        request_id,
                        filter_name,
                        extensions,
                    });
                }
                PluginAction::RequestExport {
                    request_id,
                    suggested_file_name,
                    data,
                } => {
                    self.host_requests.push(PluginHostRequest::ExportFile {
                        plugin_id: plugin_id.into(),
                        request_id,
                        suggested_file_name,
                        data,
                    });
                }
                PluginAction::SetTrackBadge {
                    song_key,
                    track_id,
                    badge_id,
                    label,
                    color,
                } => {
                    if let Some(existing) =
                        self.plugins[index].track_badges.iter_mut().find(|badge| {
                            badge.song_key == song_key
                                && badge.track_id == track_id
                                && badge.badge_id == badge_id
                        })
                    {
                        existing.label = label;
                        existing.color = color;
                    } else {
                        self.plugins[index].track_badges.push(RegisteredTrackBadge {
                            song_key,
                            track_id,
                            badge_id,
                            label,
                            color,
                        });
                    }
                }
                PluginAction::ClearTrackBadges => {
                    self.plugins[index].track_badges.clear();
                }
                PluginAction::SetClipboardText { text } => {
                    self.host_requests
                        .push(PluginHostRequest::WriteClipboardText {
                            plugin_id: plugin_id.into(),
                            text,
                        });
                }
                PluginAction::RequestClipboardText { request_id } => {
                    self.host_requests
                        .push(PluginHostRequest::ReadClipboardText {
                            plugin_id: plugin_id.into(),
                            request_id,
                        });
                }
            }
        }

        true
    }

    fn push_status_message(&mut self, message: String) {
        if self.status_messages.len() == MAX_STATUS_MESSAGES {
            self.status_messages.pop_front();
        }
        self.status_messages.push_back(message);
    }

    fn load_activation_state(&self) -> BTreeSet<String> {
        let Some(path) = &self.state_path else {
            return BTreeSet::new();
        };

        let Ok(bytes) = fs::read(path) else {
            return BTreeSet::new();
        };

        match serde_json::from_slice::<ActivationState>(&bytes) {
            Ok(state) => state.enabled,
            Err(err) => {
                log::warn!(
                    "failed to parse plugin activation state {}: {err}",
                    path.display()
                );
                BTreeSet::new()
            }
        }
    }

    fn save_activation_state(&self) -> Result<()> {
        let Some(path) = &self.state_path else {
            return Ok(());
        };

        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).with_context(|| {
                format!(
                    "failed to create plugin state directory {}",
                    parent.display()
                )
            })?;
        }

        let state = ActivationState {
            enabled: self.enabled_ids.clone(),
        };
        let bytes = serde_json::to_vec_pretty(&state)?;
        let temp_path = path.with_extension("json.tmp");
        fs::write(&temp_path, bytes)
            .with_context(|| format!("failed to write {}", temp_path.display()))?;
        fs::rename(&temp_path, path)
            .with_context(|| format!("failed to write {}", path.display()))?;
        Ok(())
    }
}

impl Drop for PluginManager {
    fn drop(&mut self) {
        self.shutdown_all();
    }
}

fn validate_action(entry: &PluginEntry, action: &PluginAction) -> Result<(), String> {
    match action {
        PluginAction::Log { .. } | PluginAction::ShowStatus { .. } => Ok(()),
        PluginAction::SetOverlay { commands } | PluginAction::SetUiOverlay { commands } => {
            if !entry.has_permission(permissions::WATERFALL_OVERLAY) {
                return Err(format!(
                    "overlay actions require the {} permission",
                    permissions::WATERFALL_OVERLAY
                ));
            }
            if commands.len() > MAX_OVERLAY_COMMANDS {
                return Err(format!(
                    "overlay has {} commands; the limit is {MAX_OVERLAY_COMMANDS}",
                    commands.len()
                ));
            }
            for command in commands {
                validate_overlay_command(command)?;
            }
            Ok(())
        }
        PluginAction::SetNoteLabelOverrides { notes } => {
            if !entry.has_permission(permissions::WATERFALL_OVERLAY) {
                return Err(format!(
                    "SetNoteLabelOverrides requires the {} permission",
                    permissions::WATERFALL_OVERLAY
                ));
            }
            if notes.len() > MAX_NOTE_LABEL_OVERRIDES {
                return Err(format!(
                    "note-label override list has {} entries; the limit is {MAX_NOTE_LABEL_OVERRIDES}",
                    notes.len()
                ));
            }
            if notes
                .iter()
                .any(|note| !note.height.is_finite() || !(0.0..=200.0).contains(&note.height))
            {
                return Err(
                    "note-label override heights must be finite values between 0 and 200".into(),
                );
            }
            Ok(())
        }
        PluginAction::SaveSongData { data } => {
            if !entry.has_permission(permissions::STORAGE_SONG_DATA) {
                return Err(format!(
                    "SaveSongData requires the {} permission",
                    permissions::STORAGE_SONG_DATA
                ));
            }
            storage::validate_data(data).map_err(|err| err.to_string())?;
            Ok(())
        }
        PluginAction::RegisterTopBarButton {
            button_id,
            label,
            icon,
        } => {
            if !entry.has_permission(permissions::UI_TOP_BAR) {
                return Err(format!(
                    "RegisterTopBarButton requires the {} permission",
                    permissions::UI_TOP_BAR
                ));
            }
            validate_ui_id(button_id)?;
            if label.trim().is_empty() && icon.is_none() {
                return Err("top-bar buttons must have a label or a host-supported icon".into());
            }
            if label.chars().count() > MAX_TOP_BAR_BUTTON_LABEL_CHARS {
                return Err(format!(
                    "top-bar button labels must be at most {MAX_TOP_BAR_BUTTON_LABEL_CHARS} characters"
                ));
            }
            let already_registered = entry
                .top_bar_buttons
                .iter()
                .any(|button| button.button_id == *button_id);
            if !already_registered && entry.top_bar_buttons.len() >= MAX_TOP_BAR_BUTTONS_PER_PLUGIN
            {
                return Err(format!(
                    "plugins may register at most {MAX_TOP_BAR_BUTTONS_PER_PLUGIN} top-bar buttons"
                ));
            }
            Ok(())
        }
        PluginAction::UnregisterTopBarButton { button_id } => {
            if !entry.has_permission(permissions::UI_TOP_BAR) {
                return Err(format!(
                    "UnregisterTopBarButton requires the {} permission",
                    permissions::UI_TOP_BAR
                ));
            }
            validate_ui_id(button_id)
        }
        PluginAction::SetTopBarExpanded { .. } => {
            if entry.has_permission(permissions::UI_TOP_BAR) {
                Ok(())
            } else {
                Err(format!(
                    "SetTopBarExpanded requires the {} permission",
                    permissions::UI_TOP_BAR
                ))
            }
        }
        PluginAction::PausePlayback => {
            if entry.has_permission(permissions::PLAYBACK_PAUSE) {
                Ok(())
            } else {
                Err(format!(
                    "PausePlayback requires the {} permission",
                    permissions::PLAYBACK_PAUSE
                ))
            }
        }
        PluginAction::RequestImport {
            request_id,
            filter_name,
            extensions,
        } => {
            if !entry.has_permission(permissions::FILE_IMPORT) {
                return Err(format!(
                    "RequestImport requires the {} permission",
                    permissions::FILE_IMPORT
                ));
            }
            validate_ui_id(request_id)?;
            if filter_name.trim().is_empty()
                || filter_name.chars().count() > MAX_FILE_FILTER_NAME_CHARS
            {
                return Err(format!(
                    "file filter names must be non-empty and at most {MAX_FILE_FILTER_NAME_CHARS} characters"
                ));
            }
            if extensions.is_empty() || extensions.len() > MAX_FILE_EXTENSIONS {
                return Err(format!(
                    "file imports must declare 1-{MAX_FILE_EXTENSIONS} extensions"
                ));
            }
            for (index, extension) in extensions.iter().enumerate() {
                if extension.is_empty()
                    || extension.len() > MAX_FILE_EXTENSION_CHARS
                    || !extension
                        .chars()
                        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
                {
                    return Err(
                        "file extensions must use 1-12 lowercase ASCII letters/digits".into(),
                    );
                }
                if extensions[..index].contains(extension) {
                    return Err(format!("duplicate file extension {extension:?}"));
                }
            }
            Ok(())
        }
        PluginAction::RequestExport {
            request_id,
            suggested_file_name,
            data,
        } => {
            if !entry.has_permission(permissions::FILE_EXPORT) {
                return Err(format!(
                    "RequestExport requires the {} permission",
                    permissions::FILE_EXPORT
                ));
            }
            validate_ui_id(request_id)?;
            validate_export_file_name(suggested_file_name)?;
            if data.len() > MAX_PLUGIN_FILE_BYTES {
                return Err(format!(
                    "export data exceeds the {MAX_PLUGIN_FILE_BYTES} byte limit"
                ));
            }
            Ok(())
        }
        PluginAction::SetTrackBadge {
            song_key,
            track_id,
            badge_id,
            label,
            ..
        } => {
            if !entry.has_permission(permissions::UI_TRACK_BADGES) {
                return Err(format!(
                    "SetTrackBadge requires the {} permission",
                    permissions::UI_TRACK_BADGES
                ));
            }
            validate_song_key(song_key)?;
            validate_ui_id(badge_id)?;
            if label.trim().is_empty() || label.chars().count() > MAX_TRACK_BADGE_LABEL_CHARS {
                return Err(format!(
                    "track badge labels must be non-empty and at most {MAX_TRACK_BADGE_LABEL_CHARS} characters"
                ));
            }
            let already_registered = entry.track_badges.iter().any(|badge| {
                badge.song_key == *song_key
                    && badge.track_id == *track_id
                    && badge.badge_id == *badge_id
            });
            if !already_registered && entry.track_badges.len() >= MAX_TRACK_BADGES_PER_PLUGIN {
                return Err(format!(
                    "plugins may register at most {MAX_TRACK_BADGES_PER_PLUGIN} track badges"
                ));
            }
            Ok(())
        }
        PluginAction::ClearTrackBadges => {
            if entry.has_permission(permissions::UI_TRACK_BADGES) {
                Ok(())
            } else {
                Err(format!(
                    "ClearTrackBadges requires the {} permission",
                    permissions::UI_TRACK_BADGES
                ))
            }
        }
        PluginAction::SetClipboardText { text } => {
            if !entry.has_permission(permissions::CLIPBOARD_WRITE) {
                return Err(format!(
                    "SetClipboardText requires the {} permission",
                    permissions::CLIPBOARD_WRITE
                ));
            }
            if text.len() > MAX_CLIPBOARD_TEXT_BYTES {
                return Err(format!(
                    "clipboard text exceeds the {MAX_CLIPBOARD_TEXT_BYTES} byte limit"
                ));
            }
            Ok(())
        }
        PluginAction::RequestClipboardText { request_id } => {
            if !entry.has_permission(permissions::CLIPBOARD_READ) {
                return Err(format!(
                    "RequestClipboardText requires the {} permission",
                    permissions::CLIPBOARD_READ
                ));
            }
            validate_ui_id(request_id)
        }
    }
}

fn validate_song_key(song_key: &str) -> Result<(), String> {
    if song_key.is_empty() || song_key.len() > MAX_SONG_KEY_CHARS {
        return Err(format!(
            "song keys must be between 1 and {MAX_SONG_KEY_CHARS} bytes"
        ));
    }
    Ok(())
}

fn validate_export_file_name(file_name: &str) -> Result<(), String> {
    if file_name.trim().is_empty() || file_name.chars().count() > MAX_EXPORT_FILE_NAME_CHARS {
        return Err(format!(
            "export file names must be non-empty and at most {MAX_EXPORT_FILE_NAME_CHARS} characters"
        ));
    }
    if file_name
        .chars()
        .any(|c| c.is_control() || matches!(c, '/' | '\\'))
    {
        return Err(
            "export file names must not contain path separators or control characters".into(),
        );
    }
    Ok(())
}

fn validate_overlay_command(command: &OverlayCommand) -> Result<(), String> {
    fn finite(value: f32, name: &str) -> Result<(), String> {
        if value.is_finite() {
            Ok(())
        } else {
            Err(format!("overlay {name} must be finite"))
        }
    }

    fn size(width: f32, height: f32) -> Result<(), String> {
        finite(width, "width")?;
        finite(height, "height")?;
        if width < 0.0 || height < 0.0 {
            return Err("overlay width and height must be nonnegative".into());
        }
        Ok(())
    }

    match command {
        OverlayCommand::Rect {
            x,
            y,
            width,
            height,
            corner_radius,
            ..
        } => {
            finite(*x, "x")?;
            finite(*y, "y")?;
            size(*width, *height)?;
            finite(*corner_radius, "corner radius")?;
        }
        OverlayCommand::Text {
            x,
            y,
            width,
            height,
            text,
            font_size,
            scroll_y,
            selection,
            caret,
            text_id,
            ..
        } => {
            finite(*x, "x")?;
            finite(*y, "y")?;
            size(*width, *height)?;
            finite(*font_size, "font size")?;
            finite(*scroll_y, "scroll offset")?;
            if !(1.0..=200.0).contains(font_size) {
                return Err("overlay font size must be between 1 and 200".into());
            }
            if text.chars().count() > MAX_OVERLAY_TEXT_CHARS {
                return Err(format!(
                    "overlay text exceeds the {MAX_OVERLAY_TEXT_CHARS} character limit"
                ));
            }
            if let Some(selection) = selection {
                for byte_index in [selection.start, selection.end] {
                    if byte_index > text.len() || !text.is_char_boundary(byte_index) {
                        return Err(
                            "overlay selection byte indexes must be UTF-8 boundaries within the text"
                                .into(),
                        );
                    }
                }
            }
            if let Some(caret) = caret
                && (caret.byte_index > text.len() || !text.is_char_boundary(caret.byte_index))
            {
                return Err(
                    "overlay caret byte index must be a UTF-8 boundary within the text".into(),
                );
            }
            if let Some(text_id) = text_id {
                validate_ui_id(text_id)?;
            }
        }
    }

    Ok(())
}

fn load_manifest(path: &std::path::Path) -> Result<PluginManifest> {
    let bytes = fs::read(path).context("failed to read manifest")?;
    let manifest: PluginManifest =
        serde_json::from_slice(&bytes).context("manifest is not valid JSON")?;
    manifest
        .validate()
        .map_err(anyhow::Error::msg)
        .context("manifest validation failed")?;
    Ok(manifest)
}

fn is_hidden_or_temporary(path: &std::path::Path) -> bool {
    path.file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.starts_with('.'))
}

#[cfg(test)]
mod tests {
    use neothesia_plugin_api::{OverlayAlign, PLUGIN_MANIFEST_FORMAT, PLUGIN_MANIFEST_VERSION};

    use super::*;

    fn entry(permissions: &[&str]) -> PluginEntry {
        PluginEntry {
            manifest: PluginManifest {
                format: PLUGIN_MANIFEST_FORMAT.into(),
                manifest_version: PLUGIN_MANIFEST_VERSION,
                id: "neothesia.test-plugin".into(),
                name: "Test".into(),
                version: "0.1.0".into(),
                description: None,
                authors: Vec::new(),
                api_version: 3,
                wasm: "test.wasm".into(),
                permissions: permissions.iter().map(|p| p.to_string()).collect(),
            },
            install_dir: PathBuf::new(),
            enabled: false,
            runtime: None,
            error: None,
            overlay: Vec::new(),
            ui_overlay: Vec::new(),
            note_label_overrides: Vec::new(),
            top_bar_buttons: Vec::new(),
            top_bar_expanded: false,
            track_badges: Vec::new(),
        }
    }

    #[test]
    fn api_v3_overlay_text_and_pointer_json_remain_deserializable() {
        let command: OverlayCommand = serde_json::from_str(
            r#"{
                "kind":"text",
                "x":0.0,"y":0.0,"width":10.0,"height":10.0,
                "text":"hello","font_size":12.0,"color":[255,255,255,255]
            }"#,
        )
        .unwrap();
        assert!(matches!(
            command,
            OverlayCommand::Text {
                wrap: false,
                scroll_y: 0.0,
                selection: None,
                caret: None,
                text_id: None,
                ..
            }
        ));

        let pointer: neothesia_plugin_api::PointerInput = serde_json::from_str(
            r#"{
                "song_key":"sha256:test",
                "phase":"pressed",
                "button":"left",
                "x":0.0,"y":0.0,"time_ms":0.0,
                "note":null
            }"#,
        )
        .unwrap();
        assert_eq!(pointer.waterfall_time_ns, 0);
    }

    fn valid_caret_text() -> OverlayCommand {
        OverlayCommand::Text {
            x: 0.0,
            y: 0.0,
            width: 10.0,
            height: 10.0,
            text: "hé".into(),
            font_size: 12.0,
            color: [255; 4],
            horizontal_align: OverlayAlign::Start,
            vertical_align: OverlayAlign::Start,
            wrap: true,
            scroll_y: 0.0,
            selection: None,
            caret: None,
            text_id: None,
        }
    }

    #[test]
    fn overlay_actions_require_permission_and_valid_geometry() {
        let command = OverlayCommand::Text {
            x: 0.0,
            y: 0.0,
            width: 10.0,
            height: 10.0,
            text: "hello".into(),
            font_size: 12.0,
            color: [255; 4],
            horizontal_align: OverlayAlign::Center,
            vertical_align: OverlayAlign::Center,
            wrap: false,
            scroll_y: 0.0,
            selection: None,
            caret: None,
            text_id: None,
        };

        assert!(
            validate_action(
                &entry(&[]),
                &PluginAction::SetOverlay {
                    commands: vec![command.clone()],
                },
            )
            .is_err()
        );
        assert!(
            validate_action(
                &entry(&[permissions::WATERFALL_OVERLAY]),
                &PluginAction::SetOverlay {
                    commands: vec![command.clone()],
                },
            )
            .is_ok()
        );
        assert!(
            validate_action(
                &entry(&[]),
                &PluginAction::SetUiOverlay {
                    commands: vec![command.clone()],
                },
            )
            .is_err()
        );
        assert!(
            validate_action(
                &entry(&[permissions::WATERFALL_OVERLAY]),
                &PluginAction::SetUiOverlay {
                    commands: vec![command],
                },
            )
            .is_ok()
        );

        let valid_caret = OverlayCommand::Text {
            x: 0.0,
            y: 0.0,
            width: 10.0,
            height: 10.0,
            text: "hé".into(),
            font_size: 12.0,
            color: [255; 4],
            horizontal_align: OverlayAlign::Start,
            vertical_align: OverlayAlign::Start,
            wrap: true,
            scroll_y: 0.0,
            selection: None,
            caret: Some(neothesia_plugin_api::OverlayCaret {
                byte_index: 3,
                color: [255; 4],
                follow: false,
            }),
            text_id: None,
        };
        assert!(
            validate_action(
                &entry(&[permissions::WATERFALL_OVERLAY]),
                &PluginAction::SetUiOverlay {
                    commands: vec![valid_caret],
                },
            )
            .is_ok()
        );

        let mut invalid_caret = valid_caret_text();
        if let OverlayCommand::Text { caret, .. } = &mut invalid_caret {
            *caret = Some(neothesia_plugin_api::OverlayCaret {
                byte_index: 2,
                color: [255; 4],
                follow: false,
            });
        }
        assert!(
            validate_action(
                &entry(&[permissions::WATERFALL_OVERLAY]),
                &PluginAction::SetUiOverlay {
                    commands: vec![invalid_caret],
                },
            )
            .is_err(),
            "byte index 2 is inside the two-byte é glyph"
        );

        let invalid = OverlayCommand::Rect {
            x: f32::NAN,
            y: 0.0,
            width: 10.0,
            height: 10.0,
            color: [255; 4],
            corner_radius: 0.0,
        };
        assert!(
            validate_action(
                &entry(&[permissions::WATERFALL_OVERLAY]),
                &PluginAction::SetOverlay {
                    commands: vec![invalid],
                },
            )
            .is_err()
        );
    }

    #[test]
    fn storage_and_ui_actions_are_capability_checked() {
        assert!(
            validate_action(
                &entry(&[]),
                &PluginAction::SaveSongData { data: "{}".into() },
            )
            .is_err()
        );
        assert!(
            validate_action(
                &entry(&[permissions::STORAGE_SONG_DATA]),
                &PluginAction::SaveSongData {
                    data: "not json".into(),
                },
            )
            .is_err()
        );
        assert!(
            validate_action(
                &entry(&[permissions::STORAGE_SONG_DATA]),
                &PluginAction::SaveSongData { data: "{}".into() },
            )
            .is_ok()
        );

        assert!(
            validate_action(
                &entry(&[]),
                &PluginAction::RegisterTopBarButton {
                    button_id: "toggle".into(),
                    label: "Toggle".into(),
                    icon: None,
                },
            )
            .is_err()
        );
        assert!(
            validate_action(
                &entry(&[permissions::UI_TOP_BAR]),
                &PluginAction::RegisterTopBarButton {
                    button_id: "Toggle".into(),
                    label: "Toggle".into(),
                    icon: None,
                },
            )
            .is_err()
        );
        assert!(
            validate_action(
                &entry(&[permissions::UI_TOP_BAR]),
                &PluginAction::RegisterTopBarButton {
                    button_id: "toggle".into(),
                    label: "Toggle".into(),
                    icon: None,
                },
            )
            .is_ok()
        );
        assert!(
            validate_action(
                &entry(&[permissions::UI_TOP_BAR]),
                &PluginAction::RegisterTopBarButton {
                    button_id: "icon-only".into(),
                    label: String::new(),
                    icon: Some(neothesia_plugin_api::PluginIcon::Fingerprint),
                },
            )
            .is_ok()
        );
        assert!(
            validate_action(
                &entry(&[permissions::UI_TOP_BAR]),
                &PluginAction::RegisterTopBarButton {
                    button_id: "empty".into(),
                    label: String::new(),
                    icon: None,
                },
            )
            .is_err()
        );
    }

    #[test]
    fn v3_actions_are_capability_checked_and_validated() {
        assert!(validate_action(&entry(&[]), &PluginAction::PausePlayback).is_err());
        assert!(
            validate_action(
                &entry(&[permissions::PLAYBACK_PAUSE]),
                &PluginAction::PausePlayback,
            )
            .is_ok()
        );

        let import = PluginAction::RequestImport {
            request_id: "import".into(),
            filter_name: "JSON".into(),
            extensions: vec!["json".into()],
        };
        assert!(validate_action(&entry(&[]), &import).is_err());
        assert!(validate_action(&entry(&[permissions::FILE_IMPORT]), &import).is_ok());
        let bad_import = PluginAction::RequestImport {
            request_id: "import".into(),
            filter_name: "JSON".into(),
            extensions: vec!["JSON".into()],
        };
        assert!(validate_action(&entry(&[permissions::FILE_IMPORT]), &bad_import).is_err());

        let export = PluginAction::RequestExport {
            request_id: "export".into(),
            suggested_file_name: "data.json".into(),
            data: "{}".into(),
        };
        assert!(validate_action(&entry(&[]), &export).is_err());
        assert!(validate_action(&entry(&[permissions::FILE_EXPORT]), &export).is_ok());
        let bad_export = PluginAction::RequestExport {
            request_id: "export".into(),
            suggested_file_name: "../data.json".into(),
            data: "{}".into(),
        };
        assert!(validate_action(&entry(&[permissions::FILE_EXPORT]), &bad_export).is_err());

        let badge = PluginAction::SetTrackBadge {
            song_key: "sha256:test".into(),
            track_id: 0,
            badge_id: "hand".into(),
            label: "L".into(),
            color: [80, 120, 200],
        };
        assert!(validate_action(&entry(&[]), &badge).is_err());
        assert!(validate_action(&entry(&[permissions::UI_TRACK_BADGES]), &badge).is_ok());

        assert!(
            validate_action(
                &entry(&[]),
                &PluginAction::SetTopBarExpanded { expanded: true },
            )
            .is_err()
        );
        assert!(
            validate_action(
                &entry(&[permissions::UI_TOP_BAR]),
                &PluginAction::SetTopBarExpanded { expanded: true },
            )
            .is_ok()
        );

        let overrides = PluginAction::SetNoteLabelOverrides {
            notes: vec![neothesia_plugin_api::NoteLabelOverride {
                track_id: 0,
                note_id: 1,
                height: 18.0,
            }],
        };
        assert!(validate_action(&entry(&[]), &overrides).is_err());
        assert!(validate_action(&entry(&[permissions::WATERFALL_OVERLAY]), &overrides,).is_ok());
        let bad_overrides = PluginAction::SetNoteLabelOverrides {
            notes: vec![neothesia_plugin_api::NoteLabelOverride {
                track_id: 0,
                note_id: 1,
                height: f32::NAN,
            }],
        };
        assert!(
            validate_action(&entry(&[permissions::WATERFALL_OVERLAY]), &bad_overrides,).is_err()
        );
    }
    #[test]
    fn clipboard_actions_require_their_api_v7_permissions() {
        assert!(
            validate_action(
                &entry(&[]),
                &PluginAction::SetClipboardText {
                    text: "copy".into()
                },
            )
            .is_err()
        );
        assert!(
            validate_action(
                &entry(&[permissions::CLIPBOARD_WRITE]),
                &PluginAction::SetClipboardText {
                    text: "copy".into()
                },
            )
            .is_ok()
        );
        assert!(
            validate_action(
                &entry(&[permissions::CLIPBOARD_READ]),
                &PluginAction::RequestClipboardText {
                    request_id: "paste".into(),
                },
            )
            .is_ok()
        );
        assert!(
            validate_action(
                &entry(&[permissions::CLIPBOARD_WRITE]),
                &PluginAction::RequestClipboardText {
                    request_id: "paste".into(),
                },
            )
            .is_err()
        );
    }
}
