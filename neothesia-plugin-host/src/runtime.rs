use std::{fs, path::Path, time::Duration};

use anyhow::{Context, Result, ensure};
use neothesia_plugin_api::{
    MAX_WASM_BYTES, PLUGIN_EVENT_EXPORT, PLUGIN_INIT_EXPORT, PLUGIN_SHUTDOWN_EXPORT, PluginAction,
    PluginCallResponse, PluginEvent, PluginHostInfo, PluginManifest,
};
use serde::Serialize;
use serde::de::DeserializeOwned;

pub struct PluginRuntime {
    plugin: extism::Plugin,
}

impl PluginRuntime {
    pub fn start(
        manifest: &PluginManifest,
        wasm_path: &Path,
        host_version: &str,
    ) -> Result<(Self, Vec<PluginAction>)> {
        let wasm_metadata = fs::metadata(wasm_path).with_context(|| {
            format!("failed to inspect plugin WASM file {}", wasm_path.display())
        })?;
        ensure!(
            wasm_metadata.len() <= MAX_WASM_BYTES,
            "plugin WASM file exceeds the {} byte limit",
            MAX_WASM_BYTES
        );

        let wasm = fs::read(wasm_path)
            .with_context(|| format!("failed to read plugin WASM file {}", wasm_path.display()))?;

        let extism_manifest = extism::Manifest::new([extism::Wasm::data(wasm)])
            .with_memory_max(1024)
            .disallow_all_hosts()
            .with_timeout(Duration::from_millis(50));

        let plugin = extism::PluginBuilder::new(extism_manifest)
            .with_wasi(false)
            .with_fuel_limit(100_000_000)
            .with_initialization_fuel_limit(50_000_000)
            .build()
            .context("failed to instantiate plugin WASM module")?;

        ensure!(
            plugin.function_exists(PLUGIN_INIT_EXPORT),
            "plugin does not export required function {PLUGIN_INIT_EXPORT}"
        );

        let mut runtime = Self { plugin };

        let host = PluginHostInfo {
            api_version: neothesia_plugin_api::PLUGIN_API_VERSION,
            host_name: "neothesia".into(),
            host_version: host_version.into(),
            plugin_id: manifest.id.clone(),
            plugin_version: manifest.version.clone(),
        };

        let response: PluginCallResponse = runtime.call(PLUGIN_INIT_EXPORT, &host)?;
        let mut actions = response.actions;

        if runtime.handles_events() {
            actions.extend(runtime.event(&PluginEvent::PluginEnabled)?);
        }

        Ok((runtime, actions))
    }

    pub fn handles_events(&self) -> bool {
        self.plugin.function_exists(PLUGIN_EVENT_EXPORT)
    }

    pub fn event(&mut self, event: &PluginEvent) -> Result<Vec<PluginAction>> {
        if !self.handles_events() {
            return Ok(Vec::new());
        }

        let response: PluginCallResponse = self.call(PLUGIN_EVENT_EXPORT, event)?;
        Ok(response.actions)
    }

    pub fn shutdown(&mut self) -> Result<()> {
        if self.plugin.function_exists(PLUGIN_SHUTDOWN_EXPORT) {
            let _: serde_json::Value = self.call(PLUGIN_SHUTDOWN_EXPORT, &serde_json::json!({}))?;
        }
        Ok(())
    }

    fn call<T: DeserializeOwned, I: Serialize>(&mut self, function: &str, input: &I) -> Result<T> {
        let input = serde_json::to_string(input).context("failed to encode plugin input")?;
        let output: String = self
            .plugin
            .call(function, input.as_str())
            .with_context(|| format!("plugin call {function} failed"))?;
        serde_json::from_str(&output)
            .with_context(|| format!("plugin function {function} returned invalid JSON"))
    }
}

impl Drop for PluginRuntime {
    fn drop(&mut self) {
        if let Err(err) = self.shutdown() {
            log::warn!("plugin shutdown failed: {err:#}");
        }
    }
}
