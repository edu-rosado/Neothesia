# Plugin Development

This document describes the initial Neothesia plugin platform and the intended GitHub workflow for developing plugins.

## Architecture overview

Plugins are WebAssembly modules executed through the Extism runtime. The Neothesia host and the plugin communicate by passing JSON strings to exported plugin functions.

The workspace contains two relevant host-side crates:

- `neothesia-plugin-api`: shared serializable types, manifest constants, API version constants, and export names;
- `neothesia-plugin-host`: package installation, plugin discovery, activation persistence, sandbox configuration, and runtime lifecycle.

The reference plugin is in `plugins/example-neothesia-plugin`.

Plugin API v1 is deliberately small. It proves the plugin pipeline without exposing Neothesia's internals prematurely. Rendering, hit-testing, input interception, plugin UI, per-song storage, and song mutation must be added as explicit versioned host capabilities before features such as finger-number annotations can become real plugins.

## Package format

A plugin package is a zip archive. The install dialog accepts `.zip` and `.neothesia-plugin` files.

API v1 uses two files in the archive root:

```text
plugin.json
your_plugin.wasm
```

Additional archive entries are not used by the current installer.

## Manifest format

Example:

```json
{
  "format": "neothesia-plugin",
  "manifest_version": 1,
  "id": "neothesia.example-plugin",
  "name": "Example Plugin",
  "version": "0.1.0",
  "description": "Reference plugin that verifies the Neothesia plugin loading pipeline.",
  "authors": ["Neothesia contributors"],
  "api_version": 1,
  "wasm": "neothesia_example_plugin.wasm",
  "permissions": []
}
```

Field rules:

| Field | Rule |
| ----- | ---- |
| `format` | Must be `neothesia-plugin` |
| `manifest_version` | Currently must be `1` |
| `id` | 3-64 characters; lowercase ASCII letters, digits, `.`, `-`, `_`; must start with a letter or digit |
| `name` | Human-readable display name |
| `version` | Human-readable plugin version |
| `description` | Optional display text |
| `authors` | Optional array of names or contact strings |
| `api_version` | Currently must be `1` |
| `wasm` | A plain `.wasm` file name in the package root; directories are not allowed |
| `permissions` | Must currently be empty because API v1 exposes no host capabilities |

The strict permissions rule is intentional. Future capabilities such as reading notes or drawing overlays will be added under a new API/permission version instead of being silently available to v1 plugins.

## Lifecycle exports

A plugin must export `neothesia_plugin_init`. The event and shutdown functions are optional.

Using the Rust PDK, the signatures look like this:

```rust
use extism_pdk::{FnResult, json, plugin_fn};
use neothesia_plugin_api::{
    PluginAction, PluginCallResponse, PluginEvent, PluginHostInfo, PluginLogLevel,
};

#[plugin_fn]
pub fn neothesia_plugin_init(input: String) -> FnResult<String> {
    let host: PluginHostInfo = json::from_str(&input)?;
    respond(vec![PluginAction::Log {
        level: PluginLogLevel::Info,
        message: format!("running on {} {}", host.host_name, host.host_version),
    }])
}

#[plugin_fn]
pub fn neothesia_plugin_event(input: String) -> FnResult<String> {
    let event: PluginEvent = json::from_str(&input)?;
    match event {
        PluginEvent::PluginEnabled => respond(vec![]),
        PluginEvent::SongLoaded { song } => respond(vec![PluginAction::ShowStatus {
            message: format!("song loaded: {}", song.name),
        }]),
    }
}

#[plugin_fn]
pub fn neothesia_plugin_shutdown(_input: String) -> FnResult<String> {
    respond(vec![])
}

fn respond(actions: Vec<PluginAction>) -> FnResult<String> {
    Ok(json::to_string(&PluginCallResponse { actions })?)
}
```

All functions receive JSON as text and return JSON as text. The normal return type is `PluginCallResponse`:

```json
{
  "actions": []
}
```

Supported v1 actions are:

- `log`, with `trace`, `debug`, `info`, `warn`, or `error` level;
- `show_status`, which surfaces a short message in the plugin UI.

Supported v1 events are:

- `plugin_enabled`;
- `song_loaded`, containing the song name, track count, note count, and duration in milliseconds.

## Runtime limits

The host currently applies these limits:

| Limit | Value |
| ----- | ----- |
| WASI | disabled |
| Network access | disabled |
| Filesystem access | disabled |
| Memory | 256 WebAssembly pages (16 MiB) |
| Normal call timeout | 250 ms |
| Normal call fuel | 1,000,000 |
| Initialization fuel | 5,000,000 |
| WASM package file size | 64 MiB |
| Manifest size | 1 MiB |

A plugin that fails or exceeds limits is reported as an error in the Plugins page; it should not crash Neothesia.

## Building the reference plugin

Install the WebAssembly target once:

```bash
rustup target add wasm32-unknown-unknown
```

Build and package the reference plugin:

```bash
cd Neothesia
plugins/example-neothesia-plugin/package.sh
```

This writes:

```text
target/neothesia-example-plugin.zip
```

You can verify the package without starting the full application:

```bash
cargo run -p neothesia-plugin-host --example run_plugin_package -- \
  target/neothesia-example-plugin.zip
```

A successful run prints that the plugin is active and shows the status generated by its `song_loaded` event.

## Creating a new Rust plugin

During early development, depending directly on the API crate in the fork is simplest:

```toml
[package]
name = "my-neothesia-plugin"
version = "0.1.0"
edition = "2024"

[lib]
crate-type = ["cdylib"]

[dependencies]
extism-pdk = "=1.4.1"
neothesia-plugin-api = { git = "https://github.com/edu-rosado/Neothesia.git", rev = "PINNED_COMMIT_OR_TAG" }
```

Pinning a commit or tag is important. Do not track a moving branch while the API is unstable.

The plugin crate should compile as a `cdylib` for `wasm32-unknown-unknown`:

```bash
cargo build --target wasm32-unknown-unknown --release
```

Then create a zip containing `plugin.json` and the compiled `.wasm` file in the archive root.

## GitHub repository workflow

### Host repository

Use the original Neothesia project as `upstream` and your fork as `origin`:

```bash
git remote rename origin upstream
git remote add origin git@github.com:YOUR_USERNAME/Neothesia.git
git fetch --all --prune
```

Keep `master` synchronized with upstream. Do feature work on branches:

```bash
git switch master
git fetch upstream
git merge --ff-only upstream/master
git push origin master

git switch -c plugin-support
```

The normal development loop is:

```bash
git status
git diff
git add ...
git commit -m "Describe the focused change"
git push
```

The first push of a new branch needs upstream tracking:

```bash
git push -u origin plugin-support
```

### Plugin repositories

While the API is changing rapidly, the reference plugin can remain inside the Neothesia fork. Once the API stabilizes, each real plugin should move to its own repository:

```text
your-account/neothesia-finger-numbers
your-account/neothesia-explain-dots
your-account/neothesia-note-editor
your-account/neothesia-plugin-template
```

A plugin repository should contain source code, the manifest, documentation, and a GitHub Actions workflow that builds the WASM artifact. Compiled WASM files and zip packages should normally be attached to GitHub Releases, not committed to source control.

Use tags for versions:

```bash
git tag -a v0.1.0 -m "First release"
git push origin v0.1.0
```

The release should include:

- the packaged plugin zip;
- checksums if possible;
- the required Neothesia/plugin API version;
- release notes.

Keep a compatibility table in the plugin README:

| Plugin version | Plugin API | Compatible host |
| -------------- | ---------- | --------------- |
| `0.1.x` | `1` | plugin-enabled fork `0.1.x` |

### Pull requests

A pull request inside your own fork is useful for review and CI even if you are the only maintainer. A pull request to upstream Neothesia should only be opened after the design has been discussed with the upstream maintainer. Plugin support is a major architectural commitment, so opening an issue or draft PR first is strongly recommended.

Small, focused pull requests are much easier to review than one large branch containing unrelated formatting, refactors, the plugin runtime, and multiple plugins.
