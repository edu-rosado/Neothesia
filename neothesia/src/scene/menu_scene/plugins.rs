use std::{hash::Hash, path::PathBuf};

use crate::{
    context::Context,
    icons,
    scene::menu_scene::{MsgFn, neo_btn, neo_btn_icon, on_async},
    utils::BoxFuture,
};

use super::{MenuScene, UiState};

pub enum PluginInstallResult {
    Installed(String),
    Canceled,
    Error(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PluginRowAction {
    None,
    Toggle,
    Uninstall,
}

fn plugin_row(
    ui: &mut nuon::Ui,
    rows: &dyn Fn(&mut nuon::Ui, nuon::SettingsRow<'_>),
    plugin: &neothesia_plugin_host::PluginInfo,
    subtitle: String,
) -> PluginRowAction {
    let mut action = PluginRowAction::None;
    let value = plugin.enabled;

    let toggle_id = nuon::Id::hash_with(|h| {
        plugin.id.hash(h);
        "toggle".hash(h);
    });
    let uninstall_id = nuon::Id::hash_with(|h| {
        plugin.id.hash(h);
        "uninstall".hash(h);
    });

    nuon::settings_row()
        .icon(icons::gear_fill_icon())
        .title(&plugin.name)
        .subtitle(subtitle)
        .body(|ui, row_w, row_h| {
            let toggle_w = 36.0;
            let toggle_h = 20.0;
            let gap = 10.0;
            let uninstall_w = 30.0;
            let uninstall_h = 30.0;

            if nuon::button()
                .border_radius([10.0; 4])
                .color(if value { [160, 81, 255] } else { [74, 68, 88] })
                .hover_color(if value { [170, 91, 255] } else { [87, 81, 101] })
                .preseed_color(if value { [140, 70, 240] } else { [97, 91, 111] })
                .x(row_w - toggle_w)
                .y(nuon::center_y(row_h, toggle_h))
                .size(toggle_w, toggle_h)
                .id(toggle_id)
                .build(ui)
            {
                action = PluginRowAction::Toggle;
            }

            let head_w = 16.0;
            let head_h = 16.0;
            let head_gap = 2.0;
            nuon::quad()
                .border_radius([8.0; 4])
                .x(if value {
                    row_w - head_w - head_gap
                } else {
                    row_w - toggle_w + head_gap
                })
                .y(nuon::center_y(row_h, head_h))
                .size(head_w, head_h)
                .color([255, 255, 255])
                .build(ui);

            let uninstall_x = row_w - toggle_w - gap - uninstall_w;
            if nuon::button()
                .border_radius([8.0; 4])
                .color([74, 68, 88])
                .hover_color([105, 55, 65])
                .preseed_color([125, 65, 75])
                .x(uninstall_x)
                .y(nuon::center_y(row_h, uninstall_h))
                .size(uninstall_w, uninstall_h)
                .id(uninstall_id)
                .icon(icons::trash_icon())
                .build(ui)
            {
                action = PluginRowAction::Uninstall;
            }
        })
        .build(ui, rows);

    action
}

impl MenuScene {
    pub fn plugins_page_ui(&mut self, ctx: &mut Context, ui: &mut nuon::Ui) {
        let win_w = ctx.window_state.logical_size.width;
        let win_h = ctx.window_state.logical_size.height;

        if self.state.plugin_pending_uninstall.is_some() {
            self.uninstall_confirmation_ui(ctx, ui);
            return;
        }

        let bottom_bar_h = 60.0;
        let bottom_padding = 10.0;
        let btn_w = 80.0;
        let btn_h = bottom_bar_h;
        let btn_y = win_h - bottom_padding - btn_h;

        nuon::translate()
            .x(bottom_padding)
            .y(btn_y)
            .build(ui, |ui| {
                if neo_btn_icon(ui, btn_w, btn_h, icons::left_arrow_icon()) {
                    self.state.go_back();
                }
            });

        nuon::translate()
            .x(win_w - bottom_padding - btn_w)
            .y(btn_y)
            .build(ui, |ui| {
                if neo_btn()
                    .size(btn_w, btn_h)
                    .icon(icons::plus_icon())
                    .tooltip("Install plugin package")
                    .build(ui)
                    && !self.state.plugin_installing
                {
                    if ctx.plugin_manager.storage_available() {
                        self.futures
                            .push(open_plugin_install_picker(&mut self.state, ctx));
                    } else {
                        self.state.plugin_status =
                            Some("Plugin storage is unavailable on this system".into());
                    }
                }
            });

        nuon::translate()
            .x(win_w - bottom_padding - btn_w * 2.0 - 10.0)
            .y(btn_y)
            .build(ui, |ui| {
                if neo_btn()
                    .size(btn_w, btn_h)
                    .icon(icons::repeat_icon())
                    .tooltip("Refresh installed plugins")
                    .build(ui)
                {
                    ctx.plugin_manager.scan();
                    self.state.plugin_status = Some("Plugin list refreshed".into());
                }
            });

        let margin_top = 40.0;
        let body_w = 650.0;

        nuon::scroll("plugins_scroll")
            .scissor_size(win_w, (win_h - bottom_bar_h).max(0.0))
            .build(ui, |ui| {
                nuon::translate()
                    .x(nuon::center_x(win_w, body_w))
                    .add_to_current(ui);
                nuon::translate().y(margin_top).add_to_current(ui);

                nuon::label()
                    .text("Plugins")
                    .size(body_w, 45.0)
                    .font_size(30.0)
                    .text_justify(nuon::TextAlign::Start)
                    .build(ui);
                nuon::translate().y(45.0).add_to_current(ui);

                nuon::label()
                    .text("Only install plugins from sources you trust. Plugin API v1 runs plugins in a WebAssembly sandbox without filesystem or network access.")
                    .color([1.0, 1.0, 1.0, 0.65])
                    .size(body_w, 42.0)
                    .font_size(13.0)
                    .text_justify(nuon::TextAlign::Start)
                    .build(ui);
                nuon::translate().y(52.0).add_to_current(ui);

                let mut messages = Vec::new();
                if let Some(message) = self.state.plugin_status.clone() {
                    messages.push(message);
                }
                if let Some(message) = ctx.plugin_manager.latest_status().map(str::to_owned)
                    && !messages.contains(&message)
                {
                    messages.push(message);
                }

                for message in messages {
                    nuon::label()
                        .text(message)
                        .color([1.0, 1.0, 1.0, 0.75])
                        .size(body_w, 28.0)
                        .font_size(13.0)
                        .text_justify(nuon::TextAlign::Start)
                        .build(ui);
                    nuon::translate().y(28.0).add_to_current(ui);
                }

                if self.state.plugin_installing {
                    nuon::label()
                        .text("Installing plugin...")
                        .color([1.0, 1.0, 1.0, 0.75])
                        .size(body_w, 28.0)
                        .font_size(13.0)
                        .text_justify(nuon::TextAlign::Start)
                        .build(ui);
                    nuon::translate().y(28.0).add_to_current(ui);
                }

                let plugins = ctx.plugin_manager.plugins();
                let scan_errors = ctx.plugin_manager.scan_errors().to_vec();

                nuon::settings_section("Installed plugins")
                    .width(body_w)
                    .build(ui, |ui, rows, spacer| {
                        if !ctx.plugin_manager.storage_available() {
                            nuon::settings_row()
                                .icon(icons::gear_fill_icon())
                                .title("Plugin storage unavailable")
                                .subtitle("Neothesia could not determine a writable plugin directory")
                                .build(ui, rows);
                            return;
                        }

                        if plugins.is_empty() {
                            nuon::settings_row()
                                .icon(icons::gear_fill_icon())
                                .title("No plugins installed")
                                .subtitle("Use the + button to install a plugin package")
                                .build(ui, rows);
                            return;
                        }

                        for (index, plugin) in plugins.iter().enumerate() {
                            if index > 0 {
                                spacer(ui);
                            }

                            let mut subtitle = format!(
                                "API {} • {} • v{}",
                                plugin.api_version,
                                plugin.status.label(),
                                plugin.version
                            );
                            if !plugin.permissions.is_empty() {
                                subtitle.push_str(&format!(
                                    " • permissions: {}",
                                    plugin.permissions.join(", ")
                                ));
                            }
                            if let Some(description) = &plugin.description {
                                subtitle.push_str(" • ");
                                subtitle.push_str(description);
                            }

                            match plugin_row(ui, rows, plugin, subtitle) {
                                PluginRowAction::Toggle => {
                                    if let Err(err) =
                                        ctx.plugin_manager.set_enabled(&plugin.id, !plugin.enabled)
                                    {
                                        self.state.plugin_status =
                                            Some(format!("Failed to update plugin: {err:#}"));
                                    }
                                }
                                PluginRowAction::Uninstall => {
                                    self.state.plugin_pending_uninstall =
                                        Some(plugin.id.clone());
                                }
                                PluginRowAction::None => {}
                            }
                        }
                    });

                if !scan_errors.is_empty() {
                    nuon::translate().y(10.0).add_to_current(ui);
                    nuon::settings_section("Plugin load errors")
                        .width(body_w)
                        .build(ui, |ui, rows, spacer| {
                            for (index, error) in scan_errors.iter().enumerate() {
                                if index > 0 {
                                    spacer(ui);
                                }
                                nuon::settings_row()
                                    .icon(icons::gear_fill_icon())
                                    .title("Invalid plugin")
                                    .subtitle(error)
                                    .build(ui, rows);
                            }
                        });
                }
            });
    }

    fn uninstall_confirmation_ui(&mut self, ctx: &mut Context, ui: &mut nuon::Ui) {
        let win_w = ctx.window_state.logical_size.width;
        let win_h = ctx.window_state.logical_size.height;

        if let Some(plugin_id) = self.state.plugin_pending_uninstall.clone() {
            let plugin_name = ctx
                .plugin_manager
                .plugins()
                .into_iter()
                .find(|plugin| plugin.id == plugin_id)
                .map(|plugin| plugin.name)
                .unwrap_or_else(|| plugin_id.clone());

            let mut cancel = false;
            let mut confirm = false;

            nuon::layer().overlay(true).build(ui, |ui| {
                nuon::quad()
                    .size(win_w, win_h)
                    .color(nuon::Color::new(0.0, 0.0, 0.0, 0.7))
                    .build(ui);

                let panel_w = 460.0;
                let panel_h = 190.0;
                nuon::translate()
                    .x(nuon::center_x(win_w, panel_w))
                    .y(nuon::center_y(win_h, panel_h))
                    .build(ui, |ui| {
                        nuon::quad()
                            .size(panel_w, panel_h)
                            .color([24, 24, 28])
                            .border_radius([10.0; 4])
                            .build(ui);

                        nuon::label()
                            .x(20.0)
                            .y(18.0)
                            .size(panel_w - 40.0, 28.0)
                            .font_size(20.0)
                            .text("Uninstall plugin?")
                            .text_justify(nuon::TextAlign::Start)
                            .build(ui);

                        nuon::label()
                            .x(20.0)
                            .y(52.0)
                            .size(panel_w - 40.0, 55.0)
                            .font_size(14.0)
                            .color([1.0, 1.0, 1.0, 0.7])
                            .text(format!(
                                "This will permanently remove {plugin_name} from this device."
                            ))
                            .text_justify(nuon::TextAlign::Start)
                            .build(ui);

                        nuon::translate().x(20.0).y(120.0).build(ui, |ui| {
                            if neo_btn().size(150.0, 50.0).label("Cancel").build(ui) {
                                cancel = true;
                            }

                            nuon::translate().x(165.0).add_to_current(ui);

                            if neo_btn().size(190.0, 50.0).label("Uninstall").build(ui) {
                                confirm = true;
                            }
                        });
                    });
            });

            if cancel {
                self.state.plugin_pending_uninstall = None;
            } else if confirm {
                match ctx.plugin_manager.uninstall(&plugin_id) {
                    Ok(()) => {
                        self.state.plugin_status =
                            Some(format!("Uninstalled plugin: {plugin_name}"));
                    }
                    Err(err) => {
                        self.state.plugin_status =
                            Some(format!("Failed to uninstall plugin: {err:#}"));
                    }
                }
                self.state.plugin_pending_uninstall = None;
            }
        }
    }
}

pub fn open_plugin_install_picker(data: &mut UiState, ctx: &Context) -> BoxFuture<MsgFn> {
    data.plugin_installing = true;
    let plugins_dir = ctx.plugin_manager.plugins_dir().cloned();

    on_async(pick_and_install_plugin(plugins_dir), |res, data, ctx| {
        data.plugin_installing = false;
        match res {
            PluginInstallResult::Installed(name) => {
                ctx.plugin_manager.scan();
                data.plugin_status = Some(format!("Installed plugin: {name}"));
            }
            PluginInstallResult::Canceled => {
                data.plugin_status = Some("Plugin installation canceled".into());
            }
            PluginInstallResult::Error(err) => {
                data.plugin_status = Some(format!("Plugin installation failed: {err}"));
            }
        }
    })
}

async fn pick_and_install_plugin(plugins_dir: Option<PathBuf>) -> PluginInstallResult {
    let Some(plugins_dir) = plugins_dir else {
        return PluginInstallResult::Error("plugin storage is unavailable".into());
    };

    let dialog = rfd::AsyncFileDialog::new()
        .add_filter("Neothesia plugin", &["zip", "neothesia-plugin"])
        .set_title("Install Neothesia plugin");

    let Some(file) = dialog.pick_file().await else {
        return PluginInstallResult::Canceled;
    };

    let package_path = file.path().to_path_buf();
    let thread = crate::utils::task::thread::spawn("plugin-installer".into(), move || {
        neothesia_plugin_host::install_package(&package_path, &plugins_dir)
            .map(|manifest| manifest.name)
            .map_err(|err| format!("{err:#}"))
    });

    match thread.join().await {
        Ok(Ok(name)) => PluginInstallResult::Installed(name),
        Ok(Err(err)) => PluginInstallResult::Error(err),
        Err(_) => PluginInstallResult::Error("plugin installer thread failed".into()),
    }
}
