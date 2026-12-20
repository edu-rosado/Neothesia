# Plugin Development

This document describes plugin API v2 and the intended GitHub workflow for developing plugins.

## Architecture overview

Plugins are WebAssembly modules executed through the Extism runtime. The Neothesia host and the plugin communicate by passing JSON strings to exported plugin functions.

The workspace contains two relevant host-side crates:

- `neothesia-plugin-api`: shared serializable types, manifest constants, permission names, API version constants, and export names;
- `neothesia-plugin-host`: package installation, plugin discovery, activation persistence, capability enforcement, sandbox configuration, runtime lifecycle, and per-song storage.

The reference plugin is in `plugins/example-neothesia-plugin`. It exercises all currently exposed API v2 capability families.

API v2 is still experimental. It is designed as the foundation for plugins such as finger-number annotations, but it is not yet a complete UI toolkit or song-editing API.

## What API v2 can and cannot do

API v2 plugins can:

- receive a full snapshot of tracks and notes when a song loads;
- use deterministic `(track_id, note_id)` note identities;
- receive per-frame playback state;
- receive host-computed visible waterfall note geometry;
- draw simple declarative rectangles and text over the waterfall;
- receive pointer presses/releases in the waterfall area, including the topmost hit note;
- register simple text buttons in the playing scene top bar;
- load and save plugin-owned opaque JSON data for the current song.

API v2 plugins cannot yet:

- construct arbitrary native/Nuon widgets;
- display host-managed popup dialogs;
- intercept or consume input before Neothesia handles it;
- mutate notes, tracks, playback, or the MIDI file;
- access the filesystem, network, environment variables, or arbitrary host memory;
- render custom GPU primitives beyond rectangles and text.

The lack of song mutation is intentional. A future mutation API must be transactional and validated, especially because changing notes requires rebuilding playback and waterfall state safely.

## Package format

A plugin package is a zip archive. The install dialog accepts `.zip` and `.neothesia-plugin` files.

API v2 uses two files in the archive root:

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
  "description": "Reference plugin for API v2.",
  "authors": ["Neothesia contributors"],
  "api_version": 2,
  "wasm": "neothesia_example_plugin.wasm",
  "permissions": [
    "song.read",
    "playback.read",
    "waterfall.overlay",
    "waterfall.input",
    "ui.top_bar",
    "storage.song_data"
  ]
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
| `api_version` | `1` or `2`; API v1 plugins remain loadable but cannot request capabilities |
| `wasm` | A plain `.wasm` file name in the package root; directories are not allowed |
| `permissions` | API v1: empty. API v2: zero or more known permission strings, without duplicates |

### Permissions

| Permission | Capability |
| ---------- | ---------- |
| `song.read` | `song_loaded` includes full `tracks` and `notes` arrays |
| `playback.read` | receives `playback_frame` events without note geometry |
| `waterfall.overlay` | receives visible note geometry in `playback_frame`; may use `set_overlay` |
| `waterfall.input` | receives `pointer_input` events for the waterfall area |
| `ui.top_bar` | may register/unregister top-bar buttons and receives their click events |
| `storage.song_data` | `song_loaded` includes plugin-owned stored data; may use `save_song_data` |

Permissions are enforced by the host. If a plugin uses an action without the required permission, returns invalid capability data, or exceeds action limits, the host disables that plugin for the session and reports an error.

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
        PluginEvent::SongUnloaded { .. } => respond(vec![]),
        PluginEvent::PlaybackFrame { .. } => respond(vec![]),
        PluginEvent::PointerInput { .. } => respond(vec![]),
        PluginEvent::TopBarButtonClicked { .. } => respond(vec![]),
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

## Events

### `plugin_enabled`

Sent after successful initialization when the plugin is enabled.

### `song_loaded`

Contains a `SongSummary`. Every plugin receives basic metadata:

- song name;
- `song_key`;
- optional content hash;
- track/note counts;
- duration in milliseconds.

With `song.read`, it also contains:

- `tracks`: track IDs, color IDs, note counts, and drum flags;
- `notes`: pitch, velocity, channel, timing, `track_id`, and deterministic per-track `note_id`.

With `storage.song_data`, `plugin_data` contains the plugin-owned opaque JSON string previously saved for this exact song, if any.

Notes are identified by `(track_id, note_id)`. `note_id` is deterministic for the exact parsed MIDI file, but it is not a universal MIDI-standard identifier. Annotation formats should also retain musical fingerprint fields such as pitch/start/end when cross-file recovery matters.

### `song_unloaded`

Sent to API v2 plugins when the user leaves the playing scene and the current song waterfall is destroyed. It contains the unloaded `song_key`. Plugins should close song-specific interaction state. The host automatically clears waterfall overlays on song load/unload because their geometry is song-specific. Plugins may save final song data while handling this event; after the event finishes there is no current song for `save_song_data`. API v1 plugins never receive this event because their event schema does not contain it.

### `playback_frame`

Sent during playing-scene frames to active plugins with `playback.read` or `waterfall.overlay`.

It contains:

- `song_key`;
- waterfall time and player time in milliseconds;
- pause/finished state;
- playback speed, animation speed, and animation offset;
- logical viewport size, keyboard top position, and scale factor;
- visible note geometry when the plugin has `waterfall.overlay`.

Visible note geometry is host-computed using the same rectangle math as the waterfall shader. Coordinates are logical viewport coordinates. `leading_y` is the edge of the note that reaches the keyboard first.

Frame events are synchronous host calls. Plugins must keep frame handling cheap; expensive or runaway plugins hit fuel/time limits and are disabled.

### `pointer_input`

Sent to plugins with `waterfall.input` for mouse presses and releases in the waterfall interaction region.

The event contains:

- logical pointer coordinates;
- pressed/released phase;
- mouse button;
- current waterfall time;
- the topmost hit note and its geometry, if the pointer is over a rendered note.

The current host implementation intentionally excludes the top-bar area (the first 75 logical pixels) and the keyboard area. Pointer motion events are not yet delivered.

Plugins cannot consume or suppress the event in API v2. They must resolve conflicts internally, for example by giving their own overlay buttons priority over a note hit underneath.

### `top_bar_button_clicked`

Sent only to the plugin that registered the clicked button. It contains the plugin-local `button_id`.

## Actions

### Always available

- `log`: write a host log message at trace/debug/info/warn/error level;
- `show_status`: surface a short message in the plugin UI.

### `set_overlay`

Requires `waterfall.overlay`. Atomically replaces the plugin's waterfall overlay. Supported commands:

- `rect`: rounded rectangle in logical viewport coordinates;
- `text`: text laid out inside a logical rectangle with horizontal/vertical alignment.

Colors are RGBA byte arrays. Rectangles are rendered before text; ordering is preserved within each kind. There is no z-index API in v2.

Limits are intentionally small: at most 512 overlay commands per update and 256 characters per text command. Coordinates and sizes must be finite.

### `save_song_data`

Requires `storage.song_data`. Saves an opaque JSON-encoded string for the current song. The host validates that the string is valid JSON and is at most 1 MiB.

The data belongs to the plugin and song identity. Plugins cannot choose arbitrary filesystem paths or access other plugins' data.

### `register_top_bar_button` / `unregister_top_bar_button`

Requires `ui.top_bar`. Registers a small text button in the playing-scene top bar. Button IDs are plugin-local and must use lowercase ASCII letters, digits, hyphens, or underscores.

Current limits:

- at most 4 buttons per plugin;
- labels at most 16 characters;
- the host may omit buttons if the window is too narrow.

This is deliberately not a full menu/popup system yet. It is enough for feature toggles and simple modes.

## Song identity and storage layout

For MIDI files loaded from bytes, `song_key` is:

```text
sha256:<hex sha256 of exact MIDI bytes>
```

Thus renaming or moving the same MIDI file preserves per-song plugin data, while byte-identical copies intentionally share it. Songs constructed without source bytes use a weaker deterministic name-based fallback.

Internal plugin data is stored outside plugin installation directories, currently under:

```text
<neothesia data dir>/plugin-song-data/<plugin-id>/<stable filename>.json
```

The file format is versioned as `neothesia-plugin-song-data` version `1` and contains the plugin ID, song key, timestamp, and plugin payload. Keeping data outside the installation directory means uninstalling a plugin binary does not silently destroy user annotations.

The host crate includes validated `export_song_data` and `import_song_data` foundations. Import replaces the internally stored value only when the file belongs to the same plugin and song identity. There is no user-facing import/export UI yet; that should be added as part of the feature plugin that consumes the storage API.

## Runtime limits

The host currently applies these limits:

| Limit | Value |
| ----- | ----- |
| WASI | disabled |
| Network access | disabled |
| Filesystem access | disabled |
| Memory | 1024 WebAssembly pages (64 MiB) |
| Normal call timeout | 50 ms |
| Normal call fuel | 100,000,000 |
| Initialization fuel | 50,000,000 |
| WASM package file size | 64 MiB |
| Manifest size | 1 MiB |
| Per-song plugin payload | 1 MiB |

A plugin that fails or exceeds limits is reported as an error in the Plugins page; it should not crash Neothesia. The relatively high fuel limit accommodates JSON deserialization of multi-thousand-note song snapshots, while the wall-clock timeout remains the primary protection against runaway frame/event calls.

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
cargo run -p neothesia-plugin-host --example run_plugin_package --   target/neothesia-example-plugin.zip
```

A successful run prints that the plugin is active. For the API v2 reference plugin it also reports one registered top-bar button, overlay commands produced by a synthetic frame event, and song data saved by a synthetic note click.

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
