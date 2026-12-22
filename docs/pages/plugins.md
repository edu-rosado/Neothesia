# Plugins

Neothesia can load sandboxed WebAssembly plugins. Plugin support is currently experimental and is available in the plugin-enabled fork.

## Plugin API v7 status

API version 7 exposes non-destructive host capabilities suitable for waterfall annotation plugins:

- song track/note snapshots with deterministic `(track_id, note_id)` note identities;
- playback state and visible waterfall note geometry;
- simple rectangle/text overlays over the waterfall, including wrapped and vertically scrollable text;
- coordination with built-in note-name labels to avoid note-head collisions;
- pointer, keyboard, and scroll input in the playing scene, including input consumption for plugin popups;
- simple plugin-contributed text or curated-icon buttons in the playing scene top bar;
- small plugin badges on track cards;
- pause requests;
- user-mediated text file import/export;
- host-mediated clipboard text read/write permissions;
- exact host-rendered editing carets, text selections, caret-follow scrolling, and interactive text hit positions;
- plugin-owned per-song JSON storage.

This is enough to implement features such as finger-number annotations as plugins. It is not a complete native UI framework, and plugins cannot mutate notes or the MIDI file.

Plugins built for older API versions can still be loaded, subject to the capabilities available to those API versions.

## Installing a plugin

1. Open the main menu.
2. Select **Plugins** (or press **P**).
3. Select the **+** button in the bottom-right corner.
4. Choose a plugin package. Packages are zip files, commonly using either `.zip` or `.neothesia-plugin` as their extension.
5. Enable the plugin using its toggle.

Use the refresh button if you copied a plugin directory manually while Neothesia was already running.

## Uninstalling a plugin

Open **Plugins**, select the trash button on the plugin row, and confirm the uninstall prompt. Uninstalling removes that plugin's installed files from the device. It intentionally does not delete the plugin's per-song data, so user annotations are not silently destroyed when a plugin binary is removed.

## Where plugins are stored

Plugins are installed in a per-user data directory:

| Platform | Plugin directory |
| -------- | ---------------- |
| Linux/other Unix | `~/.local/share/neothesia/plugins` |
| macOS | `~/Library/Application Support/neothesia/plugins` |
| Windows | a `plugins` directory next to the executable |

Each installed plugin has a directory named after its plugin ID:

```text
plugins/
└── neothesia.example-plugin/
    ├── plugin.json
    └── neothesia_example_plugin.wasm
```

The enabled/disabled state is stored separately in `plugins.json` in the parent Neothesia data directory.

Plugin-owned per-song data is stored separately under `plugin-song-data` in the same parent data directory. It is not inside the plugin installation directory. Writes are atomic and data is scoped both to the plugin ID and the exact song identity. Unreadable or incompatible storage files are preserved as `corrupt-backup` files rather than silently discarded.

Manual installation is possible by creating that directory layout and selecting refresh in the Plugins page, but using the install button is preferred because it validates the package.

## Security model

Only install plugins from sources you trust.

Plugins run in a WebAssembly sandbox with restrictive defaults:

- WASI is disabled;
- filesystem access is not provided;
- network access is not provided;
- the host does not register Extism's HTTP or filesystem module-loading features;
- plugin memory is capped at 1024 WebAssembly pages (64 MiB);
- plugin calls have execution time and fuel limits;
- file import/export is user-mediated and does not expose arbitrary filesystem paths to the plugin.

This is meaningful isolation, but it is not a reason to install unknown binaries carelessly. WebAssembly plugins are still executable code, and API v7 deliberately gives capable plugins access to song, overlay, input, file-content, clipboard, pause, and per-song data capabilities according to their manifest permissions.

Before installing a plugin, check its permission list in the package manifest or documentation. For example, a waterfall visualization plugin normally should not need file import/export or keyboard input.

## Troubleshooting

### A plugin shows an error status

The error text is shown in the plugin row. Common causes are:

- the WASM file is missing or corrupt;
- the plugin was built for an incompatible plugin API;
- the plugin does not export the required lifecycle functions;
- the plugin exceeded a time, fuel, or memory limit;
- the plugin used an action without declaring the required permission;
- the plugin returned malformed JSON or invalid capability data.

Disable and re-enable the plugin to retry loading it.

### A plugin directory is invalid

Invalid installed directories are reported in the **Plugin load errors** section. Check that `plugin.json` exists in the plugin directory and that all required manifest fields are present.

### Installation says the plugin already exists

Plugin IDs must be unique. Uninstall the existing copy first, or install a package with a different plugin ID.
