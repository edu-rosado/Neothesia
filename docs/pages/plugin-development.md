# Plugin Development

This document describes plugin API v7 and the intended GitHub workflow for developing plugins.

## Architecture overview

Plugins are WebAssembly modules executed through the Extism runtime. The Neothesia host and the plugin communicate by passing JSON strings to exported plugin functions.

The workspace contains two relevant host-side crates:

- `neothesia-plugin-api`: shared serializable types, manifest constants, permission names, limits, API version constants, and export names;
- `neothesia-plugin-host`: package installation, plugin discovery, activation persistence, capability enforcement, sandbox configuration, runtime lifecycle, host-mediated file requests, and per-song storage.

The reference plugin is in `plugins/example-neothesia-plugin`. It intentionally remains an API v6 plugin as a backwards-compatibility fixture while the current host/API version is v7. Complete real-world consumers are the separate finger-numbers and explanation-dots plugins; the host crate also contains end-to-end host-level verification harnesses for both.

API v7 is still experimental, but it is sufficient for non-destructive waterfall annotation plugins. It is not a song-editing API.

## What API v7 can and cannot do

API v7 plugins can:

- receive a full snapshot of tracks and notes when a song is selected or loaded;
- use deterministic `(track_id, note_id)` note identities and exact nanosecond timing fields;
- receive per-frame playback state;
- receive host-computed visible waterfall note geometry;
- draw simple declarative rectangles and text over the waterfall, including wrapped and vertically scrollable text;
- declare note-head label occupancy so built-in note names move aside or yield to higher-priority plugin labels;
- receive pointer presses/releases in the waterfall area, including the topmost hit note and exact waterfall timestamp;
- receive keyboard and mouse-wheel/precision-touchpad scroll input in the playing scene;
- consume input events before Neothesia's built-in handlers process them;
- register simple text or curated-icon buttons in the playing scene top bar;
- keep the top bar expanded while a plugin-owned menu anchored beneath it is open;
- register small badges/buttons on track cards in the track-selection screen;
- load and save plugin-owned opaque JSON data for the current song;
- ask the host to pause playback;
- ask the host for user-mediated UTF-8 text file import/export dialogs;
- render exact host-calculated text selections and use exact caret-follow scrolling;
- receive exact press/drag/release byte positions for interactive overlay text;
- read or write clipboard text through explicit host-mediated clipboard permissions.

API v7 plugins cannot:

- construct arbitrary native/Nuon widgets;
- mutate notes, tracks, playback position, or the MIDI file;
- resume playback (pause is intentionally one-way);
- access the filesystem, network, environment variables, or arbitrary host memory;
- render custom GPU primitives beyond rectangles and text;
- receive generic pointer motion or pointer events inside the top bar/keyboard areas (API v7 text hit-testing is limited to press/drag/release over declared interactive text).

Declarative overlay menus and popups are possible by combining overlay planes, pointer/scroll input, keyboard input, input consumption, and host-rendered text carets. This is intentionally less flexible than native widgets, but it is portable and sandbox-friendly.

The lack of song mutation is intentional. A future mutation API must be transactional and validated, especially because changing notes requires rebuilding playback and waterfall state safely.

## Package format

A plugin package is a zip archive. The install dialog accepts `.zip` and `.neothesia-plugin` files.

API v7 uses two files in the archive root:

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
  "description": "Example plugin manifest.",
  "authors": ["Neothesia contributors"],
  "api_version": 7,
  "wasm": "neothesia_example_plugin.wasm",
  "permissions": [
    "song.read",
    "playback.read",
    "waterfall.overlay",
    "waterfall.input",
    "ui.top_bar",
    "storage.song_data",
    "playback.pause",
    "keyboard.input",
    "file.import",
    "file.export",
    "ui.track_badges"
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
| `api_version` | `1` through `7`; older plugins remain loadable subject to their original capability model |
| `wasm` | A plain `.wasm` file name in the package root; directories are not allowed |
| `permissions` | Zero or more known permission strings, without duplicates. API v1 must not declare permissions. Permissions may not come from a newer API than the manifest declares. |

### Permissions

| Permission | Introduced | Capability |
| ---------- | ---------- | ---------- |
| `song.read` | v2 | song selection/load events include full `tracks` and `notes` arrays |
| `playback.read` | v2 | receives `playback_frame` events without note geometry |
| `waterfall.overlay` | v2 | receives visible note geometry; may use overlay and note-label override actions |
| `waterfall.input` | v2 | receives pointer and scroll input events for the waterfall area |
| `ui.top_bar` | v2 | may register top-bar buttons and control transient top-bar expansion |
| `storage.song_data` | v2 | song events include plugin-owned stored data; may use `save_song_data` |
| `playback.pause` | v3 | may request that playback pause |
| `keyboard.input` | v3 | receives keyboard presses/releases in the playing scene |
| `file.import` | v3 | may request a user-mediated UTF-8 file import dialog |
| `file.export` | v3 | may request a user-mediated text file export dialog |
| `ui.track_badges` | v3 | may register small badges/buttons on track cards |
| `clipboard.read` | v7 | may request asynchronous host-mediated clipboard text reads |
| `clipboard.write` | v7 | may write text to the user clipboard through the host |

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
    let actions = match event {
        PluginEvent::PluginEnabled => vec![],
        PluginEvent::SongSelected { song } => vec![PluginAction::ShowStatus {
            message: format!("song selected: {}", song.name),
        }],
        PluginEvent::SongLoaded { song } => vec![PluginAction::ShowStatus {
            message: format!("song loaded: {}", song.name),
        }],
        _ => vec![],
    };
    respond(actions)
}

#[plugin_fn]
pub fn neothesia_plugin_shutdown(_input: String) -> FnResult<String> {
    respond(vec![])
}

fn respond(actions: Vec<PluginAction>) -> FnResult<String> {
    Ok(json::to_string(&PluginCallResponse {
        actions,
        consume_input: false,
    })?)
}
```

All functions receive JSON as text and return JSON as text. The normal return type is `PluginCallResponse`:

```json
{
  "actions": [],
  "consume_input": false
}
```

`consume_input` is meaningful only while handling `pointer_input`, `keyboard_input`, `scroll_input`, or `text_pointer_input`. When true, Neothesia's built-in handlers do not process that same event. It is ignored for all other events. If a plugin returns invalid actions and is disabled, its consumption request is also ignored.

For modal plugin popups, consume both the press and release phases of relevant keys. For example, if Escape closes a popup on release but the press was not consumed—or the release is allowed through after closing—the host may also process Escape as “leave the playing scene.”

## Events

### `plugin_enabled`

Sent after successful initialization when the plugin is enabled.

### `song_selected`

API v3 and newer. Sent when a song becomes selected in the menu, before playback necessarily starts. This is the correct time to prepare track badges or other menu-visible song state.

Like `song_loaded`, it contains a `SongSummary` with permission-dependent tracks, notes, and plugin data. `save_song_data` actions handled while a song is selected are associated with that selected song.

### `song_loaded`

Sent when the playing scene is entered. It contains a `SongSummary`. Every plugin receives basic metadata:

- song name;
- `song_key`;
- optional content hash;
- track/note counts;
- duration in milliseconds.

With `song.read`, it also contains:

- `tracks`: track IDs, color IDs, note counts, and drum flags;
- `notes`: pitch, velocity, channel, millisecond convenience timing, exact nanosecond timing, `track_id`, and deterministic per-track `note_id`.

With `storage.song_data`, `plugin_data` contains the plugin-owned opaque JSON string previously saved for this exact song, if any.

Notes are identified by `(track_id, note_id)`. `note_id` is deterministic for the exact parsed MIDI file, but it is not a universal MIDI-standard identifier. Annotation formats should also retain musical fingerprint fields such as pitch/start/end when cross-file recovery matters.

### `song_unloaded`

Sent to API v2 and newer plugins when the user leaves the playing scene and the current song waterfall is destroyed. It contains the unloaded `song_key`. Plugins should close song-specific interaction state. The host automatically clears waterfall overlays, note-label overrides, and transient top-bar expansion on song load/unload because they are song-specific. Plugins may save final song data while handling this event; after the event finishes there is no current playback song for `save_song_data`. API v1 plugins never receive this event because their event schema does not contain it.

### `playback_frame`

Sent during playing-scene frames to active plugins with `playback.read` or `waterfall.overlay`.

It contains:

- `song_key`;
- waterfall time and player time in milliseconds;
- pause/finished state;
- playback speed, animation speed, and animation offset;
- logical viewport size, keyboard top position, and scale factor;
- visible note geometry when the plugin has `waterfall.overlay`.

Visible note geometry is host-computed using the same rectangle math as the waterfall shader. Coordinates are logical viewport coordinates. `leading_y` is the edge of the note that reaches the keyboard first. Hidden tracks and percussion are already excluded by the host waterfall note list.

Frame events are synchronous host calls. Plugins must keep frame handling cheap; expensive or runaway plugins hit fuel/time limits and are disabled.

### `pointer_input`

Sent to plugins with `waterfall.input` for mouse presses and releases in the waterfall interaction region.

The event contains:

- logical pointer coordinates;
- pressed/released phase;
- mouse button;
- current waterfall time;
- `waterfall_time_ns`, the signed musical timestamp represented by the pointer's vertical waterfall position (API v4);
- the topmost hit note and its geometry, if the pointer is over a rendered note.

The current host implementation intentionally excludes the top-bar area (the first 75 logical pixels) and the keyboard area. Pointer motion events are not delivered.

A plugin can consume the event by returning `consume_input: true`. Plugins implementing overlay buttons/popups should give those hitboxes priority over a note hit underneath.

### `scroll_input`

API v6 and newer. Sent to plugins with `waterfall.input` for mouse-wheel and precision-touchpad scroll events while the cursor is in the waterfall interaction region.

The event contains logical cursor coordinates, horizontal/vertical logical deltas, and the current waterfall time. Positive `delta_y` follows winit's convention and means scroll up. Line-based wheel input is normalized to 60 logical pixels per line; pixel-based input is converted from physical to logical pixels. Plugins implementing scrollable content normally subtract `delta_y` from their content offset and clamp the result.

Scroll events can be consumed like pointer and keyboard events.

### `text_pointer_input`

API v7 and newer. Sent only to the owning plugin when the user presses, drags, or releases over a `text` overlay command that declared `text_id`. Unlike generic pointer input, the host calculates `byte_index` using the real shaped, wrapped, aligned, clipped, and currently scrolled text layout. The byte index is therefore suitable for precise caret placement and mouse-drag selection without duplicating font metrics in the plugin.

The event contains logical viewport coordinates, press/drag/release phase, current modifier state, waterfall time, the plugin-local `text_id`, and the exact `byte_index`. Drag events continue while the mouse remains held even if the pointer leaves the original text rectangle; the host clamps hit-testing to the rectangle so dragging past an edge can continue selection. The terminating release is consumed by the host input path and is not also delivered as ordinary `pointer_input`, preventing accidental button activation at the drag end point.

Interactive text IDs follow the same lowercase ASCII/digit/hyphen/underscore validation as other plugin UI IDs and should be unique among the plugin's currently visible interactive text commands.

### `clipboard_text_finished`

API v7 and newer. Delivered only to the plugin that requested clipboard text. The result is either `loaded` with UTF-8 clipboard text or `failed` with a host error message. Clipboard text is limited to 1 MiB.

### `keyboard_input`

Sent to plugins with `keyboard.input` for key presses and releases in the playing scene.

The event contains:

- pressed/released phase;
- a normalized lowercase key name such as `escape`, `space`, `enter`, `backspace`, `delete`, `arrow_up`, `1`, or `a`;
- text produced by the key when available;
- shift/control/alt/super state;
- whether the event was generated by key repeat.

A plugin can consume keyboard input. This is essential for modal popup accelerators and for preventing Escape from both closing a plugin popup and leaving the scene.

### `file_import_finished`

Delivered to the requesting plugin after a host-mediated import dialog completes. The result is one of:

- `loaded` with UTF-8 file content;
- `canceled`;
- `failed` with a host error message.

The host enforces a 2 MiB import limit and rejects non-UTF-8 content before delivering it as text.

### `file_export_finished`

Delivered to the requesting plugin after a host-mediated export dialog completes. The result is `saved`, `canceled`, or `failed`.

### `top_bar_button_clicked`

Sent only to the plugin that registered the clicked button. It contains the plugin-local `button_id`.

### `track_badge_clicked`

Sent only to the plugin that registered the clicked badge. It contains `song_key`, `track_id`, and the plugin-local `badge_id`.

## Actions

### Always available

- `log`: write a host log message at trace/debug/info/warn/error level;
- `show_status`: surface a short message in the plugin UI.

### `set_overlay`

Requires `waterfall.overlay`. Atomically replaces the plugin's ordinary waterfall overlay. This plane is intended for persistent visual annotations such as note labels, markers, and dots. Supported commands:

- `rect`: rounded rectangle in logical viewport coordinates;
- `text`: text laid out inside a logical rectangle with horizontal/vertical alignment. API v4 adds an optional `wrap` flag; when true, the host word-wraps text to the rectangle width.

Colors are RGBA byte arrays. Rectangles are rendered before text within the plane; ordering is preserved within each kind.

Limits are intentionally small: at most 512 overlay commands per update and 1,536 characters per text command. Coordinates and sizes must be finite.

### `set_ui_overlay`

Requires `waterfall.overlay`. API v5 atomically replaces a second, higher waterfall overlay plane intended for temporary interactive chrome: menus, popups, dialogs, and editing controls.

The compositing contract is:

1. ordinary overlay rectangles from all plugins;
2. ordinary overlay selection highlights from all plugins;
3. ordinary overlay text from all plugins;
4. UI overlay rectangles from all plugins;
5. UI overlay selection highlights from all plugins;
6. UI overlay text from all plugins;
7. host-rendered editing carets for the corresponding plane.

Consequently, a UI popup background can cover note labels emitted by another plugin, while text within each plane remains above that plane's background rectangles. This is deliberately not a general z-index system. Plugins should use the UI plane only while temporary UI is open and should not use it to make persistent annotations permanently obscure other plugins.

API v5 also adds an optional `caret` object to `text` commands. It contains a UTF-8 `byte_index` and RGBA `color`. The host computes the shaped, word-wrapped caret position, including multiline text, and renders a thin blinking vertical caret. The byte index must be within the text and on a UTF-8 character boundary. Plugins should render only the source text itself; do not insert a caret glyph into the string.

API v6 adds optional `scroll_y` to `text` commands. This vertical content offset is applied before clipping while the clipping rectangle remains fixed, making scrollable text possible. The host clamps the effective offset to the shaped content height for that rectangle. Plugins still own their logical scroll state and scrollbar UI; they should handle `scroll_input` and choose suitable maximum offsets. Because exact font metrics are host-dependent, a small amount of harmless internal overscroll is preferable to making the end unreachable.

API v7 adds three text-editing capabilities:

- optional `selection` with byte `start`, byte `end`, and RGBA color. The host calculates exact highlight spans from the shaped and word-wrapped text, clips them to the text rectangle, and renders them below the text but above popup backgrounds;
- optional caret `follow`. When true, the host adjusts the effective vertical scroll using real text metrics so the caret becomes visible immediately at either overflow edge. Plugins normally set it after typing/caret movement and clear it while the user intentionally scrolls away with the wheel or PageUp/PageDown;
- optional `text_id`, which enables exact `text_pointer_input` hit-testing for caret placement and mouse-drag selection.

Selection and caret byte indexes must be UTF-8 boundaries within the accompanying source text. Newlines are logical line separators. Plugins should continue to store caret/selection state as byte indexes and must preserve Unicode boundary safety during editing.

The same size and validation limits as `set_overlay` apply.

### `set_note_label_overrides`

Requires `waterfall.overlay`. Declares which visible note heads are occupied by plugin-rendered labels. Each entry contains `(track_id, note_id)` and the logical vertical `height` occupied at the head.

The host uses this information when rendering built-in note-name labels:

- if the note body has enough vertical room, the note name is shifted away from the head;
- if there is not enough room, the plugin label takes priority and the note name is omitted;
- unannotated notes are unaffected.

This action is normally updated together with `set_overlay` because visibility and geometry are frame-dependent. At most 512 overrides are accepted, with heights between 0 and 200 logical pixels.

### `save_song_data`

Requires `storage.song_data`. Saves an opaque JSON-encoded string for the current song. The host validates that the string is valid JSON and is at most 1 MiB.

The data belongs to the plugin and song identity. Plugins cannot choose arbitrary filesystem paths or access other plugins' data. Host writes are atomic: a temporary file is written first and then renamed over the target.

### `register_top_bar_button` / `unregister_top_bar_button`

Requires `ui.top_bar`. Registers a small button in the playing-scene top bar. Button IDs are plugin-local and must use lowercase ASCII letters, digits, hyphens, or underscores.

A button normally has a text label. It may instead specify one of the host-supported `PluginIcon` values; when the label is empty and an icon is present, the host renders a compact icon-only button. Currently supported icons are `fingerprint` and `chat_square_text`. Every button must have either a non-empty label or an icon.

Current limits:

- at most 4 buttons per plugin;
- labels at most 16 characters;
- the host may omit buttons if the window is too narrow.

Re-registering an existing button ID updates its label and icon. Plugins can use this for simple active-state indication.

### `set_top_bar_expanded`

Requires `ui.top_bar`. Sets whether this plugin is requesting the playing-scene top bar to remain expanded. Use it while a plugin-owned menu anchored beneath the top bar is open, and set it back to false when the menu closes.

This is transient UI state. The host clears it when the plugin stops, fails, or the song changes.

### `pause_playback`

Requires `playback.pause`. Asks the host to pause playback. There is intentionally no resume action; resuming is a user-controlled operation. The request is processed by the playing scene. Duplicate pause requests are harmless.

### `request_import`

Requires `file.import`. Asks the host to show a user-mediated open-file dialog for a UTF-8 text file.

Fields:

- `request_id`: plugin-local lowercase ID;
- `filter_name`: short display name;
- `extensions`: 1-8 lowercase ASCII alphanumeric extensions.

The host validates IDs, filter names, duplicate extensions, and extension format. Completion is delivered as `file_import_finished`.

### `request_export`

Requires `file.export`. Asks the host to show a user-mediated save-file dialog and write plugin-supplied UTF-8 text.

The suggested file name must be a plain file name: no path separators or control characters. Export payloads are limited to 2 MiB. Completion is delivered as `file_export_finished`.

### `set_clipboard_text`

Requires `clipboard.write`. Writes UTF-8 text to the user's clipboard through the host. The operation is asynchronous inside the host but intentionally does not produce a completion event. Payloads are limited to 1 MiB.

### `request_clipboard_text`

Requires `clipboard.read`. Requests the current clipboard text. Completion is delivered asynchronously as `clipboard_text_finished` to the requesting plugin only. Clipboard access can fail when the clipboard is empty, unavailable, owned by another application, or contains non-text data; plugins should surface failure without corrupting editor state.

### `set_track_badge` / `clear_track_badges`

Requires `ui.track_badges`. Adds or replaces a compact plugin-owned badge on a track card in the track-selection page.

`set_track_badge` fields:

- `song_key`;
- `track_id`;
- plugin-local `badge_id`;
- label, at most 8 characters;
- RGB color.

The host may display only a small number of badges per card because of layout space; the current track card shows at most four. Labels should normally be one or two characters, such as `?`, `L`, or `R`.

`clear_track_badges` removes all badges owned by the plugin. Re-registering the same `(song_key, track_id, badge_id)` updates label and color.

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

The file format is versioned as `neothesia-plugin-song-data` version `1` and contains the plugin ID, song key, timestamp, and plugin payload. Keeping data outside the installation directory means uninstalling a plugin binary does not silently destroy user annotations. If an existing storage file itself is unreadable or incompatible, the host preserves it under a `corrupt-backup` name before replacement rather than silently discarding it.

The host crate includes validated `export_song_data` and `import_song_data` foundations. Import replaces the internally stored value only when the file belongs to the same plugin and song identity. Feature plugins such as finger-numbers normally implement their own user-facing domain-specific JSON format on top of `request_import`/`request_export` instead.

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
| File import/export payload | 2 MiB |
| Clipboard text payload | 1 MiB |
| Overlay commands per update | 512 |
| Overlay text length | 1,536 characters |
| Note-label overrides | 512 |
| Top-bar buttons per plugin | 4 |
| Track badges per plugin | 256 |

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
cargo run -p neothesia-plugin-host --example run_plugin_package -- \
  target/neothesia-example-plugin.zip
```

A successful run prints that the plugin is active. For the API v6 reference plugin it also reports top-bar registration, track badge state, host request generation, overlay commands produced by synthetic frame events, and song data saved by a synthetic note click.

## Creating a new Rust plugin

During early development, depending directly on the API crate in the fork is simplest:

```toml
[package]
name = "my-neothesia-plugin"
version = "0.1.0"
edition = "2021"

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
| `0.1.x` | `7` | plugin-enabled fork with API v7 support |

### Pull requests

A pull request inside your own fork is useful for review and CI even if you are the only maintainer. A pull request to upstream Neothesia should only be opened after the design has been discussed with the upstream maintainer. Plugin support is a major architectural commitment, so opening an issue or draft PR first is strongly recommended.

Small, focused pull requests are much easier to review than one large branch containing unrelated formatting, refactors, the plugin runtime, and multiple plugins.
