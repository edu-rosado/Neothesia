use std::{
    fs,
    io::Read,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

use anyhow::{Context, Result, bail, ensure};
use neothesia_plugin_api::{MAX_MANIFEST_BYTES, MAX_WASM_BYTES, PluginManifest};

pub fn install_package(package_path: &Path, plugins_dir: &Path) -> Result<PluginManifest> {
    let file = fs::File::open(package_path)
        .with_context(|| format!("failed to open plugin package {}", package_path.display()))?;
    let mut archive = zip::ZipArchive::new(file).with_context(|| {
        format!(
            "{} is not a readable Neothesia plugin package",
            package_path.display()
        )
    })?;

    let manifest_bytes = read_limited(&mut archive, "plugin.json", MAX_MANIFEST_BYTES)
        .context("failed to read plugin.json from package")?;
    let manifest: PluginManifest = serde_json::from_slice(&manifest_bytes)
        .context("plugin.json is not valid plugin manifest JSON")?;
    manifest
        .validate()
        .map_err(anyhow::Error::msg)
        .context("plugin manifest validation failed")?;

    let wasm_bytes = read_limited(&mut archive, &manifest.wasm, MAX_WASM_BYTES)
        .with_context(|| format!("failed to read {} from package", manifest.wasm))?;

    let target_dir = plugins_dir.join(&manifest.id);
    if target_dir.exists() {
        bail!(
            "plugin {} is already installed; uninstall it before installing another copy",
            manifest.id
        );
    }

    fs::create_dir_all(plugins_dir).with_context(|| {
        format!(
            "failed to create plugins directory {}",
            plugins_dir.display()
        )
    })?;

    let temp_dir = temporary_install_dir(plugins_dir, &manifest.id);
    fs::create_dir(&temp_dir).with_context(|| {
        format!(
            "failed to create temporary plugin directory {}",
            temp_dir.display()
        )
    })?;

    let install_result = (|| {
        fs::write(temp_dir.join("plugin.json"), &manifest_bytes)
            .context("failed to write plugin manifest")?;
        fs::write(temp_dir.join(&manifest.wasm), &wasm_bytes)
            .context("failed to write plugin WASM file")?;
        fs::rename(&temp_dir, &target_dir)
            .with_context(|| format!("failed to move plugin into {}", target_dir.display()))?;
        Ok::<(), anyhow::Error>(())
    })();

    if let Err(err) = install_result {
        if temp_dir.exists() {
            fs::remove_dir_all(&temp_dir).ok();
        }
        return Err(err);
    }

    Ok(manifest)
}

fn read_limited(
    archive: &mut zip::ZipArchive<fs::File>,
    name: &str,
    limit: u64,
) -> Result<Vec<u8>> {
    let mut entry = archive
        .by_name(name)
        .with_context(|| format!("package does not contain required entry {name}"))?;
    let mut bytes = Vec::new();
    entry
        .by_ref()
        .take(limit + 1)
        .read_to_end(&mut bytes)
        .with_context(|| format!("failed to read {name}"))?;
    ensure!(
        bytes.len() as u64 <= limit,
        "{name} exceeds the {limit} byte limit"
    );
    Ok(bytes)
}

fn temporary_install_dir(plugins_dir: &Path, plugin_id: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or_default();
    plugins_dir.join(format!(
        ".installing-{plugin_id}-{}-{nanos}",
        std::process::id()
    ))
}
