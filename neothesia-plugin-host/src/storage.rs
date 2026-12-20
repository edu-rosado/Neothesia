use std::{
    fs,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

use anyhow::{Context, Result, ensure};
use neothesia_plugin_api::{MAX_PLUGIN_SONG_DATA_BYTES, validate_plugin_id};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

pub const SONG_DATA_FORMAT: &str = "neothesia-plugin-song-data";
pub const SONG_DATA_FORMAT_VERSION: u32 = 1;

#[derive(Debug, Serialize, Deserialize)]
struct SongDataFile {
    format: String,
    format_version: u32,
    plugin_id: String,
    song_key: String,
    updated_at_unix_ms: u64,
    data: serde_json::Value,
}

pub fn song_data_root(plugins_dir: &Path) -> PathBuf {
    plugins_dir
        .parent()
        .unwrap_or(plugins_dir)
        .join("plugin-song-data")
}

pub fn song_data_file_path(root: &Path, plugin_id: &str, song_key: &str) -> PathBuf {
    root.join(plugin_id)
        .join(format!("{}.json", stable_file_name(song_key)))
}

pub fn validate_data(data: &str) -> Result<serde_json::Value> {
    ensure!(
        data.len() <= MAX_PLUGIN_SONG_DATA_BYTES,
        "plugin song data exceeds the {MAX_PLUGIN_SONG_DATA_BYTES} byte limit"
    );

    serde_json::from_str(data).context("plugin song data must be a JSON-encoded value")
}

pub fn load_song_data(root: &Path, plugin_id: &str, song_key: &str) -> Result<Option<String>> {
    let path = song_data_file_path(root, plugin_id, song_key);
    if !path.exists() {
        return Ok(None);
    }

    let stored = match read_song_data_file(&path) {
        Ok(stored) => stored,
        Err(err) => {
            preserve_corrupt_song_data_file(&path);
            return Err(err);
        }
    };
    ensure!(
        stored.plugin_id == plugin_id,
        "stored plugin id {:?} does not match {plugin_id:?}",
        stored.plugin_id
    );
    ensure!(
        stored.song_key == song_key,
        "stored song key does not match the requested song"
    );

    Ok(Some(serde_json::to_string(&stored.data)?))
}

pub fn save_song_data(root: &Path, plugin_id: &str, song_key: &str, data: &str) -> Result<()> {
    validate_plugin_id(plugin_id).map_err(anyhow::Error::msg)?;
    ensure!(!song_key.is_empty(), "song key must not be empty");
    let data = validate_data(data)?;

    let path = song_data_file_path(root, plugin_id, song_key);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).with_context(|| {
            format!(
                "failed to create plugin song data directory {}",
                parent.display()
            )
        })?;
    }

    let stored = SongDataFile {
        format: SONG_DATA_FORMAT.into(),
        format_version: SONG_DATA_FORMAT_VERSION,
        plugin_id: plugin_id.into(),
        song_key: song_key.into(),
        updated_at_unix_ms: SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as u64,
        data,
    };

    write_song_data_file(&path, &stored)
}

pub fn export_song_data(
    root: &Path,
    plugin_id: &str,
    song_key: &str,
    destination: &Path,
) -> Result<()> {
    let source = song_data_file_path(root, plugin_id, song_key);
    let stored = read_song_data_file(&source).with_context(|| {
        format!("no readable song data exists for plugin {plugin_id} and this song")
    })?;
    ensure!(
        stored.plugin_id == plugin_id && stored.song_key == song_key,
        "stored song data identity does not match the requested export"
    );
    write_song_data_file(destination, &stored)
}

/// Import a song-data file, replacing the current internally stored value.
/// The file must have been produced for the same plugin and song identity.
pub fn import_song_data(root: &Path, plugin_id: &str, song_key: &str, source: &Path) -> Result<()> {
    let stored = read_song_data_file(source)?;
    ensure!(
        stored.plugin_id == plugin_id,
        "song data belongs to plugin {:?}, not {plugin_id:?}",
        stored.plugin_id
    );
    ensure!(
        stored.song_key == song_key,
        "song data belongs to a different song"
    );

    let destination = song_data_file_path(root, plugin_id, song_key);
    if let Some(parent) = destination.parent() {
        fs::create_dir_all(parent).with_context(|| {
            format!(
                "failed to create plugin song data directory {}",
                parent.display()
            )
        })?;
    }
    write_song_data_file(&destination, &stored)
}

fn read_song_data_file(path: &Path) -> Result<SongDataFile> {
    let bytes = fs::read(path)
        .with_context(|| format!("failed to read plugin song data {}", path.display()))?;
    ensure!(
        // Pretty-printed JSON can be substantially larger than the compact payload
        // because of whitespace. Keep a generous outer file limit, then enforce the
        // real payload limit after parsing.
        bytes.len() <= 8 * 1024 * 1024,
        "plugin song data file {} is too large",
        path.display()
    );

    let stored: SongDataFile = serde_json::from_slice(&bytes)
        .with_context(|| format!("invalid plugin song data file {}", path.display()))?;

    ensure!(
        stored.format == SONG_DATA_FORMAT,
        "invalid plugin song data format {:?}",
        stored.format
    );
    ensure!(
        stored.format_version == SONG_DATA_FORMAT_VERSION,
        "unsupported plugin song data format version {}",
        stored.format_version
    );
    validate_plugin_id(&stored.plugin_id).map_err(anyhow::Error::msg)?;
    ensure!(!stored.song_key.is_empty(), "song key must not be empty");

    let encoded_data = serde_json::to_string(&stored.data)?;
    ensure!(
        encoded_data.len() <= MAX_PLUGIN_SONG_DATA_BYTES,
        "plugin song data payload exceeds the {MAX_PLUGIN_SONG_DATA_BYTES} byte limit"
    );

    Ok(stored)
}

fn preserve_corrupt_song_data_file(path: &Path) {
    if !path.exists() {
        return;
    }

    let timestamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis();
    let backup_path = path.with_extension(format!("corrupt-backup-{timestamp}"));
    match fs::rename(path, &backup_path) {
        Ok(()) => log::warn!(
            "preserved unreadable plugin song data as {}",
            backup_path.display()
        ),
        Err(err) => log::warn!(
            "failed to preserve unreadable plugin song data {}: {err}",
            path.display()
        ),
    }
}

fn write_song_data_file(path: &Path, stored: &SongDataFile) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).with_context(|| {
            format!(
                "failed to create plugin song data directory {}",
                parent.display()
            )
        })?;
    }

    let bytes = serde_json::to_vec_pretty(stored)?;
    let temp_path = path.with_extension("json.tmp");
    fs::write(&temp_path, bytes)
        .with_context(|| format!("failed to write {}", temp_path.display()))?;
    fs::rename(&temp_path, path).with_context(|| format!("failed to write {}", path.display()))?;
    Ok(())
}

fn stable_file_name(song_key: &str) -> String {
    let digest = Sha256::digest(song_key.as_bytes());
    let mut out = String::with_capacity(digest.len() * 2);
    for byte in digest {
        use std::fmt::Write as _;
        write!(&mut out, "{byte:02x}").expect("writing to a string cannot fail");
    }
    out
}
