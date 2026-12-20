use serde::{Deserialize, Serialize};

pub const PLUGIN_MANIFEST_FORMAT: &str = "neothesia-plugin";
pub const PLUGIN_MANIFEST_VERSION: u32 = 1;
pub const PLUGIN_API_VERSION: u32 = 1;

pub const PLUGIN_INIT_EXPORT: &str = "neothesia_plugin_init";
pub const PLUGIN_SHUTDOWN_EXPORT: &str = "neothesia_plugin_shutdown";
pub const PLUGIN_EVENT_EXPORT: &str = "neothesia_plugin_event";

pub const MAX_WASM_BYTES: u64 = 64 * 1024 * 1024;
pub const MAX_MANIFEST_BYTES: u64 = 1024 * 1024;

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

        if self.api_version != PLUGIN_API_VERSION {
            return Err(format!(
                "unsupported plugin API version {}; expected {PLUGIN_API_VERSION}",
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

        if !self.permissions.is_empty() {
            return Err(
                "plugin API version 1 does not expose host capabilities yet; permissions must be empty"
                    .into(),
            );
        }

        Ok(())
    }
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

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PluginHostInfo {
    pub api_version: u32,
    pub host_name: String,
    pub host_version: String,
    pub plugin_id: String,
    pub plugin_version: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SongSummary {
    pub name: String,
    pub track_count: usize,
    pub note_count: usize,
    pub duration_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum PluginEvent {
    PluginEnabled,
    SongLoaded { song: SongSummary },
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PluginCallResponse {
    #[serde(default)]
    pub actions: Vec<PluginAction>,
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
