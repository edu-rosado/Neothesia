use std::{
    collections::{BTreeSet, VecDeque},
    fs,
    path::PathBuf,
};

use anyhow::{Context, Result};
use neothesia_plugin_api::{PluginAction, PluginEvent, PluginLogLevel, PluginManifest};
use serde::{Deserialize, Serialize};

use crate::runtime::PluginRuntime;

const MAX_STATUS_MESSAGES: usize = 20;

#[derive(Debug, Clone)]
pub struct PluginInfo {
    pub id: String,
    pub name: String,
    pub version: String,
    pub description: Option<String>,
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

struct PluginEntry {
    manifest: PluginManifest,
    install_dir: PathBuf,
    enabled: bool,
    runtime: Option<PluginRuntime>,
    error: Option<String>,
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
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct ActivationState {
    #[serde(default)]
    enabled: BTreeSet<String>,
}

pub struct PluginManager {
    plugins_dir: Option<PathBuf>,
    state_path: Option<PathBuf>,
    host_version: String,
    plugins: Vec<PluginEntry>,
    enabled_ids: BTreeSet<String>,
    scan_errors: Vec<String>,
    status_messages: VecDeque<String>,
}

impl PluginManager {
    pub fn new(plugins_dir: Option<PathBuf>, host_version: impl Into<String>) -> Self {
        let state_path = plugins_dir
            .as_ref()
            .and_then(|dir| dir.parent())
            .map(|data_dir| data_dir.join("plugins.json"));

        let mut manager = Self {
            plugins_dir,
            state_path,
            host_version: host_version.into(),
            plugins: Vec::new(),
            enabled_ids: BTreeSet::new(),
            scan_errors: Vec::new(),
            status_messages: VecDeque::new(),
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

    pub fn dispatch_event(&mut self, event: &PluginEvent) {
        for index in 0..self.plugins.len() {
            if self.plugins[index].runtime.is_none() {
                continue;
            }

            let result = {
                let entry = &mut self.plugins[index];
                entry.runtime.as_mut().expect("checked above").event(event)
            };

            let plugin_id = self.plugins[index].manifest.id.clone();
            match result {
                Ok(actions) => self.process_actions(&plugin_id, actions),
                Err(err) => {
                    let message = format!("{err:#}");
                    log::warn!(
                        "plugin {} failed while handling an event: {message}",
                        self.plugins[index].manifest.id
                    );
                    self.plugins[index].error = Some(message);
                    self.plugins[index].runtime = None;
                }
            }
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
    }

    fn process_actions(&mut self, plugin_id: &str, actions: Vec<PluginAction>) {
        for action in actions {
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
            }
        }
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
