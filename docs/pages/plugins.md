# Plugins

Neothesia can load sandboxed WebAssembly plugins. Plugin support is currently experimental and is available in the plugin-enabled fork.

## Plugin API v1 status

API version 1 intentionally exposes only a small foundation:

- plugin installation, activation, deactivation, and removal;
- plugin lifecycle callbacks;
- a notification when a song is loaded;
- plugin log and status messages.

It does **not** yet expose note rendering, waterfall overlays, pointer input, custom plugin UI, per-song storage, or song editing. Those capabilities need explicit host APIs and are planned for later API versions.

## Installing a plugin

1. Open the main menu.
2. Select **Plugins** (or press **P**).
3. Select the **+** button in the bottom-right corner.
4. Choose a plugin package. Packages are zip files, commonly using either `.zip` or `.neothesia-plugin` as their extension.
5. Enable the plugin using its toggle.

Use the refresh button if you copied a plugin directory manually while Neothesia was already running.

## Uninstalling a plugin

Open **Plugins**, select the trash button on the plugin row, and confirm the uninstall prompt. Uninstalling removes that plugin's installed files from the device. It does not currently delete any data the plugin may have stored elsewhere; API v1 plugins do not yet have a host storage capability.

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

Manual installation is possible by creating that directory layout and selecting refresh in the Plugins page, but using the install button is preferred because it validates the package.

## Security model

Only install plugins from sources you trust.

API v1 plugins run in a WebAssembly sandbox with restrictive defaults:

- WASI is disabled;
- filesystem access is not provided;
- network access is not provided;
- the host does not register Extism's HTTP or filesystem module-loading features;
- plugin memory is capped at 256 WebAssembly pages (16 MiB);
- plugin calls have execution time and fuel limits.

This is meaningful isolation, but it is not a reason to install unknown binaries carelessly. WebAssembly plugins are still executable code, and future plugin APIs will deliberately give plugins access to more song and UI information.

## Troubleshooting

### A plugin shows an error status

The error text is shown in the plugin row. Common causes are:

- the WASM file is missing or corrupt;
- the plugin was built for an incompatible plugin API;
- the plugin does not export the required lifecycle functions;
- the plugin exceeded a time, fuel, or memory limit;
- the plugin returned malformed JSON.

Disable and re-enable the plugin to retry loading it.

### A plugin directory is invalid

Invalid installed directories are reported in the **Plugin load errors** section. Check that `plugin.json` exists in the plugin directory and that all required manifest fields are present.

### Installation says the plugin already exists

Plugin IDs must be unique. Uninstall the existing copy first, or install a package with a different plugin ID.
