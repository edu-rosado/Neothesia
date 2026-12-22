use midi_file::midly::MidiMessage;
use neothesia_core::render::{
    GlowRenderer, GuidelineRenderer, NoteLabels, QuadRenderer, TextRenderer,
};
use std::{future::Future, time::Duration};
use winit::{
    event::{ElementState, MouseButton, WindowEvent},
    keyboard::{Key, NamedKey},
};

use self::top_bar::TopBar;

use super::{NuonRenderer, Scene};
use crate::{
    NeothesiaEvent,
    context::Context,
    render::WaterfallRenderer,
    scene::MouseToMidiEventState,
    song::Song,
    utils::{BoxFuture, noop_waker_ref, window::WinitEvent},
};

mod keyboard;
pub use keyboard::Keyboard;

pub(crate) mod midi_player;
use midi_player::MidiPlayer;
use plugin_overlay::PluginOverlayRenderer;

mod rewind_controller;
use rewind_controller::RewindController;

mod toast_manager;
use toast_manager::ToastManager;

mod animation;
mod plugin_overlay;
mod top_bar;

type MsgFn = Box<dyn FnOnce(&mut PlayingScene, &mut Context)>;

#[derive(Clone)]
struct ActiveOverlayTextDrag {
    plugin_id: String,
    text_id: String,
}

fn on_async<T, Fut, FN>(future: Fut, f: FN) -> BoxFuture<MsgFn>
where
    T: 'static,
    Fut: Future<Output = T> + Send + 'static,
    FN: FnOnce(T, &mut PlayingScene, &mut Context) + Send + 'static,
{
    Box::pin(async {
        let res = future.await;
        let f: MsgFn = Box::new(move |scene, ctx| f(res, scene, ctx));
        f
    })
}

pub struct PlayingScene {
    keyboard: Keyboard,
    waterfall: WaterfallRenderer,
    guidelines: GuidelineRenderer,
    text_renderer: TextRenderer,
    nuon_renderer: NuonRenderer,

    note_labels: Option<NoteLabels>,

    player: MidiPlayer,
    rewind_controller: RewindController,
    quad_renderer_bg: QuadRenderer,
    quad_renderer_fg: QuadRenderer,
    glow: Option<GlowRenderer>,
    toast_manager: ToastManager,

    nuon: nuon::Ui,
    mouse_to_midi_state: MouseToMidiEventState,

    deduced_chord_name: String,

    top_bar: TopBar,
    plugin_overlay: PluginOverlayRenderer,
    active_text_drag: Option<ActiveOverlayTextDrag>,
    song_key: String,

    context: std::task::Context<'static>,
    futures: Vec<BoxFuture<MsgFn>>,
}

impl PlayingScene {
    pub fn new(ctx: &mut Context, song: Song) -> Self {
        let keyboard = Keyboard::new(ctx, song.config.clone());

        let keyboard_layout = keyboard.layout();

        let guidelines = GuidelineRenderer::new(
            keyboard_layout.clone(),
            *keyboard.pos(),
            ctx.config.vertical_guidelines(),
            ctx.config.horizontal_guidelines(),
            song.file.measures.clone(),
        );

        let hidden_tracks: Vec<usize> = song
            .config
            .tracks
            .iter()
            .filter(|t| !t.visible)
            .map(|t| t.track_id)
            .collect();

        let mut waterfall = WaterfallRenderer::new(
            &ctx.gpu,
            &song.file.tracks,
            &hidden_tracks,
            &ctx.config,
            &ctx.transform,
            keyboard_layout.clone(),
        );

        let text_renderer = ctx.text_renderer_factory.new_renderer();

        let note_labels = ctx.config.note_labels().then_some(NoteLabels::new(
            *keyboard.pos(),
            waterfall.notes(),
            ctx.config.waterfall_note_naming(),
            ctx.text_renderer_factory.new_renderer(),
        ));

        let song_key = crate::plugin_integration::song_key(&song.file);
        let player = MidiPlayer::new(
            ctx.output_manager.connection().clone(),
            song,
            keyboard_layout.range.clone(),
            ctx.config.separate_channels(),
        );
        waterfall.update(player.time_without_lead_in());

        let quad_renderer_bg = ctx.quad_renderer_factory.new_renderer();
        let quad_renderer_fg = ctx.quad_renderer_factory.new_renderer();

        let glow = ctx.config.glow().then_some(GlowRenderer::new(
            &ctx.gpu,
            &ctx.transform,
            keyboard.layout(),
        ));

        Self {
            keyboard,
            guidelines,
            note_labels,
            text_renderer,
            nuon_renderer: NuonRenderer::new(ctx),

            waterfall,
            player,
            rewind_controller: RewindController::new(),
            quad_renderer_bg,
            quad_renderer_fg,
            glow,
            toast_manager: ToastManager::default(),

            nuon: nuon::Ui::new(),
            mouse_to_midi_state: MouseToMidiEventState::default(),
            deduced_chord_name: String::new(),

            top_bar: TopBar::new(),
            plugin_overlay: PluginOverlayRenderer::new(ctx),
            active_text_drag: None,
            song_key,

            context: std::task::Context::from_waker(noop_waker_ref()),
            futures: Vec::new(),
        }
    }

    fn update_glow(&mut self, delta: Duration) {
        let Some(glow) = &mut self.glow else {
            return;
        };

        glow.clear();

        let keys = &self.keyboard.layout().keys;
        let states = self.keyboard.key_states();

        for (key, state) in keys.iter().zip(states) {
            let Some(color) = state.pressed_by_file() else {
                continue;
            };

            glow.push(
                key.id(),
                *color,
                key.x(),
                self.keyboard.pos().y,
                key.width(),
                delta,
            );
        }
    }

    fn update_chord_identifier(&mut self, enabled: bool) {
        if !enabled {
            return;
        }

        let start = self.keyboard.layout().range.start();
        let notes = self
            .keyboard
            .key_states()
            .iter()
            .enumerate()
            .filter(|(_, state)| state.pressed_by_user().is_some())
            .map(|(id, _)| id as u8 + start)
            .collect::<Vec<_>>();

        self.deduced_chord_name = super::freeplay::chords::deduce_name(&notes).unwrap_or_default();
    }

    #[profiling::function]
    fn update_midi_player(&mut self, ctx: &Context, delta: Duration) -> f32 {
        if self.top_bar.is_looper_active() && self.player.time() > self.top_bar.loop_end_timestamp()
        {
            self.player.set_time(self.top_bar.loop_start_timestamp());
            self.keyboard.reset_notes();
        }

        if self.player.play_along().are_required_keys_pressed() {
            let delta = (delta / 10) * (ctx.config.speed_multiplier() * 10.0) as u32;
            let midi_events = self.player.update(delta);
            self.keyboard.file_midi_events(&ctx.config, &midi_events);
        }

        self.player.time_without_lead_in() + ctx.config.animation_offset()
    }

    fn dispatch_plugin_frame(&mut self, ctx: &mut Context, time: f32) {
        if !ctx.plugin_manager.wants_playback_frames() {
            return;
        }

        let scale_factor = ctx.window_state.scale_factor as f32;
        let animation_speed = ctx.config.animation_speed();
        let viewport_height = ctx.window_state.logical_size.height;
        let visible_notes = crate::plugin_integration::visible_notes(
            self.waterfall.notes().as_slice(),
            self.keyboard.layout(),
            viewport_height,
            animation_speed,
            scale_factor,
            time,
        );

        let frame = neothesia_plugin_host::api::PlaybackFrame {
            song_key: self.song_key.clone(),
            time_ms: time as f64 * 1000.0,
            player_time_ms: self.player.time().as_secs_f64() * 1000.0,
            paused: self.player.is_paused(),
            finished: self.player.is_finished(),
            speed_multiplier: ctx.config.speed_multiplier(),
            animation_speed,
            animation_offset: ctx.config.animation_offset(),
            viewport_width: ctx.window_state.logical_size.width,
            viewport_height,
            keyboard_top: self.keyboard.pos().y,
            scale_factor,
            notes: visible_notes,
        };

        ctx.plugin_manager
            .dispatch_event(&neothesia_plugin_host::api::PluginEvent::PlaybackFrame { frame });
    }

    fn hit_test_interactive_overlay_text(
        &self,
        ctx: &Context,
        x: f32,
        y: f32,
    ) -> Option<(String, String, usize)> {
        fn scan_groups(
            groups: Vec<(&str, &[neothesia_plugin_host::api::OverlayCommand])>,
            x: f32,
            y: f32,
        ) -> Option<(String, String, usize)> {
            for (plugin_id, commands) in groups.into_iter().rev() {
                for command in commands.iter().rev() {
                    let neothesia_plugin_host::api::OverlayCommand::Text {
                        text_id: Some(text_id),
                        ..
                    } = command
                    else {
                        continue;
                    };
                    if let Some(byte_index) =
                        plugin_overlay::overlay_text_byte_index(command, x, y, false)
                    {
                        return Some((plugin_id.to_string(), text_id.clone(), byte_index));
                    }
                }
            }
            None
        }

        // The UI plane is above all ordinary overlays. Within each plane, later
        // plugins/commands render above earlier ones, so hit-test in reverse order.
        scan_groups(ctx.plugin_manager.ui_overlay_commands_by_plugin(), x, y)
            .or_else(|| scan_groups(ctx.plugin_manager.overlay_commands_by_plugin(), x, y))
    }

    fn interactive_overlay_text_byte_index(
        &self,
        ctx: &Context,
        plugin_id: &str,
        text_id: &str,
        x: f32,
        y: f32,
    ) -> Option<usize> {
        let groups = ctx
            .plugin_manager
            .ui_overlay_commands_by_plugin()
            .into_iter()
            .chain(ctx.plugin_manager.overlay_commands_by_plugin());
        for (owner, commands) in groups {
            if owner != plugin_id {
                continue;
            }
            for command in commands.iter().rev() {
                let neothesia_plugin_host::api::OverlayCommand::Text {
                    text_id: Some(command_text_id),
                    ..
                } = command
                else {
                    continue;
                };
                if command_text_id == text_id {
                    return plugin_overlay::overlay_text_byte_index(command, x, y, true);
                }
            }
        }
        None
    }

    fn dispatch_overlay_text_pointer(
        &mut self,
        ctx: &mut Context,
        drag: &ActiveOverlayTextDrag,
        phase: neothesia_plugin_host::api::TextPointerPhase,
        x: f32,
        y: f32,
        byte_index: usize,
    ) -> bool {
        let modifiers = ctx.window_state.modifiers_state;
        let time = self.player.time_without_lead_in() + ctx.config.animation_offset();
        let input = neothesia_plugin_host::api::TextPointerInput {
            song_key: self.song_key.clone(),
            text_id: drag.text_id.clone(),
            phase,
            x,
            y,
            byte_index,
            time_ms: time as f64 * 1000.0,
            shift: modifiers.shift_key(),
            ctrl: modifiers.control_key(),
            alt: modifiers.alt_key(),
            super_key: modifiers.super_key(),
        };
        ctx.plugin_manager.dispatch_event_to(
            &drag.plugin_id,
            &neothesia_plugin_host::api::PluginEvent::TextPointerInput { input },
        )
    }

    /// Handle exact press/drag/release interaction with overlay text that declared
    /// an API v7 `text_id`. Ordinary pointer input is still delivered for the press
    /// itself, but drag motion and the terminating release are consumed here so they
    /// cannot simultaneously trigger rewind or unrelated popup button clicks.
    fn handle_plugin_text_pointer_input(&mut self, ctx: &mut Context, event: &WindowEvent) -> bool {
        if !ctx.plugin_manager.wants_pointer_input() {
            return false;
        }

        match event {
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Left,
                ..
            } => {
                let x = ctx.window_state.cursor_logical_position.x;
                let y = ctx.window_state.cursor_logical_position.y;
                if y < 75.0 || y >= self.keyboard.pos().y {
                    return false;
                }
                if let Some((plugin_id, text_id, byte_index)) =
                    self.hit_test_interactive_overlay_text(ctx, x, y)
                {
                    let drag = ActiveOverlayTextDrag { plugin_id, text_id };
                    self.dispatch_overlay_text_pointer(
                        ctx,
                        &drag,
                        neothesia_plugin_host::api::TextPointerPhase::Pressed,
                        x,
                        y,
                        byte_index,
                    );
                    self.active_text_drag = Some(drag);
                }
                false
            }
            WindowEvent::CursorMoved { .. } => {
                if !ctx.window_state.left_mouse_btn {
                    self.active_text_drag = None;
                    return false;
                }
                let Some(drag) = self.active_text_drag.clone() else {
                    return false;
                };
                let x = ctx.window_state.cursor_logical_position.x;
                let y = ctx.window_state.cursor_logical_position.y;
                if let Some(byte_index) = self.interactive_overlay_text_byte_index(
                    ctx,
                    &drag.plugin_id,
                    &drag.text_id,
                    x,
                    y,
                ) {
                    self.dispatch_overlay_text_pointer(
                        ctx,
                        &drag,
                        neothesia_plugin_host::api::TextPointerPhase::Dragged,
                        x,
                        y,
                        byte_index,
                    );
                }
                true
            }
            WindowEvent::MouseInput {
                state: ElementState::Released,
                button: MouseButton::Left,
                ..
            } => {
                let Some(drag) = self.active_text_drag.take() else {
                    return false;
                };
                let x = ctx.window_state.cursor_logical_position.x;
                let y = ctx.window_state.cursor_logical_position.y;
                if let Some(byte_index) = self.interactive_overlay_text_byte_index(
                    ctx,
                    &drag.plugin_id,
                    &drag.text_id,
                    x,
                    y,
                ) {
                    self.dispatch_overlay_text_pointer(
                        ctx,
                        &drag,
                        neothesia_plugin_host::api::TextPointerPhase::Released,
                        x,
                        y,
                        byte_index,
                    );
                }
                true
            }
            _ => false,
        }
    }

    fn handle_plugin_pointer_input(&mut self, ctx: &mut Context, event: &WindowEvent) -> bool {
        if !ctx.plugin_manager.wants_pointer_input() {
            return false;
        }

        let WindowEvent::MouseInput { state, button, .. } = event else {
            return false;
        };

        let phase = match state {
            ElementState::Pressed => neothesia_plugin_host::api::PointerPhase::Pressed,
            ElementState::Released => neothesia_plugin_host::api::PointerPhase::Released,
        };
        let button = match button {
            MouseButton::Left => neothesia_plugin_host::api::PluginMouseButton::Left,
            MouseButton::Right => neothesia_plugin_host::api::PluginMouseButton::Right,
            MouseButton::Middle => neothesia_plugin_host::api::PluginMouseButton::Middle,
            MouseButton::Back => neothesia_plugin_host::api::PluginMouseButton::Back,
            MouseButton::Forward => neothesia_plugin_host::api::PluginMouseButton::Forward,
            MouseButton::Other(_) => neothesia_plugin_host::api::PluginMouseButton::Other,
        };

        let x = ctx.window_state.cursor_logical_position.x;
        let y = ctx.window_state.cursor_logical_position.y;
        let keyboard_top = self.keyboard.pos().y;

        // The first 75 logical pixels belong to the top bar/progress area, and the
        // keyboard begins at keyboard_top. Plugin waterfall input is intentionally
        // limited to the region between those two UI layers.
        if y < 75.0 || y >= keyboard_top {
            return false;
        }

        // Compute the event time directly from the player rather than using the
        // previous frame's cached value. Rewind events are processed earlier in
        // this same input handler and can otherwise make hit-testing one frame stale.
        let time = self.player.time_without_lead_in() + ctx.config.animation_offset();
        let scale_factor = ctx.window_state.scale_factor as f32;
        let animation_speed = ctx.config.animation_speed();
        let viewport_height = ctx.window_state.logical_size.height;
        let hit = crate::plugin_integration::hit_test_note(
            self.waterfall.notes().as_slice(),
            self.keyboard.layout(),
            viewport_height,
            animation_speed,
            scale_factor,
            time,
            (x, y),
        );
        let waterfall_time = crate::plugin_integration::waterfall_time_at_y(
            viewport_height,
            animation_speed,
            scale_factor,
            time,
            y,
        );
        let waterfall_time_ns = (waterfall_time * 1_000_000_000.0)
            .round()
            .clamp(i64::MIN as f64, i64::MAX as f64) as i64;

        let pointer = neothesia_plugin_host::api::PointerInput {
            song_key: self.song_key.clone(),
            phase,
            button,
            x,
            y,
            time_ms: time as f64 * 1000.0,
            waterfall_time_ns,
            note: hit,
        };
        ctx.plugin_manager
            .dispatch_event(&neothesia_plugin_host::api::PluginEvent::PointerInput { pointer })
    }

    fn handle_plugin_scroll_input(&mut self, ctx: &mut Context, event: &WindowEvent) -> bool {
        if !ctx.plugin_manager.wants_pointer_input() {
            return false;
        }

        let WindowEvent::MouseWheel { delta, .. } = event else {
            return false;
        };

        let x = ctx.window_state.cursor_logical_position.x;
        let y = ctx.window_state.cursor_logical_position.y;
        let keyboard_top = self.keyboard.pos().y;
        if y < 75.0 || y >= keyboard_top {
            return false;
        }

        let scale_factor = ctx.window_state.scale_factor as f32;
        let (delta_x, delta_y) = match delta {
            winit::event::MouseScrollDelta::LineDelta(x, y) => (x * 60.0, y * 60.0),
            winit::event::MouseScrollDelta::PixelDelta(position) => (
                position.x as f32 / scale_factor,
                position.y as f32 / scale_factor,
            ),
        };
        let time = self.player.time_without_lead_in() + ctx.config.animation_offset();
        let input = neothesia_plugin_host::api::ScrollInput {
            song_key: self.song_key.clone(),
            x,
            y,
            delta_x,
            delta_y,
            time_ms: time as f64 * 1000.0,
        };
        ctx.plugin_manager
            .dispatch_event(&neothesia_plugin_host::api::PluginEvent::ScrollInput { input })
    }

    fn handle_plugin_keyboard_input(&mut self, ctx: &mut Context, event: &WindowEvent) -> bool {
        if !ctx.plugin_manager.wants_keyboard_input() {
            return false;
        }

        let WindowEvent::KeyboardInput {
            event: key_event, ..
        } = event
        else {
            return false;
        };

        let phase = match key_event.state {
            ElementState::Pressed => neothesia_plugin_host::api::PointerPhase::Pressed,
            ElementState::Released => neothesia_plugin_host::api::PointerPhase::Released,
        };
        let modifiers = ctx.window_state.modifiers_state;
        let input = neothesia_plugin_host::api::KeyboardInput {
            song_key: self.song_key.clone(),
            phase,
            key: plugin_key_name(&key_event.logical_key),
            text: key_event
                .text
                .as_ref()
                .map(|text| text.as_str().to_string()),
            shift: modifiers.shift_key(),
            ctrl: modifiers.control_key(),
            alt: modifiers.alt_key(),
            super_key: modifiers.super_key(),
            repeat: key_event.repeat,
        };

        ctx.plugin_manager
            .dispatch_event(&neothesia_plugin_host::api::PluginEvent::KeyboardInput { input })
    }

    fn dispatch_futures(&mut self, ctx: &mut Context) {
        let mut callbacks = Vec::new();
        self.futures
            .retain_mut(|future| match future.as_mut().poll(&mut self.context) {
                std::task::Poll::Ready(callback) => {
                    callbacks.push(callback);
                    false
                }
                std::task::Poll::Pending => true,
            });

        for callback in callbacks {
            callback(self, ctx);
        }
    }

    #[profiling::function]
    fn resize(&mut self, ctx: &mut Context) {
        self.keyboard.resize(ctx);

        self.guidelines.set_layout(self.keyboard.layout().clone());
        self.guidelines.set_pos(*self.keyboard.pos());
        if let Some(note_labels) = self.note_labels.as_mut() {
            note_labels.set_pos(*self.keyboard.pos());
        }

        self.waterfall
            .resize(&ctx.config, self.keyboard.layout().clone());
    }
}

impl Scene for PlayingScene {
    fn is_playing_scene(&self) -> bool {
        true
    }

    fn plugin_song_key(&self) -> Option<&str> {
        Some(&self.song_key)
    }

    #[profiling::function]
    fn update(&mut self, ctx: &mut Context, delta: Duration) {
        self.quad_renderer_bg.clear();
        self.quad_renderer_fg.clear();

        self.dispatch_futures(ctx);
        self.rewind_controller.update(&mut self.player, ctx, delta);
        self.toast_manager.update(&mut self.text_renderer);

        let time = self.update_midi_player(ctx, delta);
        self.waterfall.update(time);
        self.guidelines.update(
            &mut self.quad_renderer_bg,
            ctx.config.animation_speed(),
            ctx.window_state.scale_factor as f32,
            time,
            ctx.window_state.logical_size,
        );
        self.keyboard
            .update(&mut self.quad_renderer_fg, &mut self.text_renderer);
        self.update_chord_identifier(ctx.config.chord_identifier());
        if let Some(note_labels) = self.note_labels.as_mut() {
            let note_head_overrides = ctx.plugin_manager.note_label_overrides();
            note_labels.update(
                ctx.window_state.physical_size,
                ctx.window_state.scale_factor as f32,
                self.keyboard.renderer(),
                ctx.config.animation_speed(),
                time,
                Some(&note_head_overrides),
            );
        }

        self.update_glow(delta);

        TopBar::update(self, ctx);

        self.dispatch_plugin_frame(ctx, time);
        let overlay_commands = ctx.plugin_manager.overlay_commands();
        let ui_overlay_commands = ctx.plugin_manager.ui_overlay_commands();
        self.plugin_overlay.update(
            ctx,
            &overlay_commands,
            &ui_overlay_commands,
            self.keyboard.pos().y,
        );

        if ctx.config.chord_identifier() {
            nuon::label()
                .text(&self.deduced_chord_name)
                .font_size(25.0)
                .y(self.keyboard.pos().y - 35.0)
                .height(25.0)
                .width(ctx.window_state.logical_size.width)
                .build(&mut self.nuon);
        }

        super::render_nuon(&mut self.nuon, &mut self.nuon_renderer, ctx);

        self.quad_renderer_bg.prepare();
        self.quad_renderer_fg.prepare();

        if let Some(glow) = &mut self.glow {
            glow.prepare();
        }

        #[cfg(debug_assertions)]
        self.text_renderer.queue_fps(
            ctx.fps_ticker.avg(),
            self.top_bar
                .topbar_expand_animation
                .animate_bool(5.0, 80.0, ctx.frame_timestamp),
        );
        self.text_renderer.update(
            ctx.window_state.physical_size,
            ctx.window_state.scale_factor as f32,
        );

        if self.player.is_finished() && !self.player.is_paused() {
            ctx.proxy
                .send_event(NeothesiaEvent::MainMenu(Some(self.player.song().clone())))
                .ok();
        }
    }

    #[profiling::function]
    fn render<'pass>(&'pass mut self, rpass: &mut wgpu_jumpstart::RenderPass<'pass>) {
        self.quad_renderer_bg.render(rpass);
        self.waterfall.render(rpass);
        if let Some(note_labels) = self.note_labels.as_mut() {
            note_labels.render(rpass);
        }
        self.plugin_overlay.render(rpass);
        self.quad_renderer_fg.render(rpass);
        if let Some(glow) = &self.glow {
            glow.render(rpass);
        }
        self.text_renderer.render(rpass);

        self.nuon_renderer.render(rpass);
    }

    fn window_event(&mut self, ctx: &mut Context, event: &WindowEvent) {
        if self.handle_plugin_keyboard_input(ctx, event)
            || self.handle_plugin_text_pointer_input(ctx, event)
            || self.handle_plugin_pointer_input(ctx, event)
            || self.handle_plugin_scroll_input(ctx, event)
        {
            return;
        }

        self.rewind_controller
            .handle_window_event(ctx, event, &mut self.player);

        if self.rewind_controller.is_rewinding() {
            self.keyboard.reset_notes();
        }

        if event.back_mouse_pressed() || event.key_released(Key::Named(NamedKey::Escape)) {
            ctx.proxy
                .send_event(NeothesiaEvent::MainMenu(Some(self.player.song().clone())))
                .ok();
        }

        if event.key_released(Key::Named(NamedKey::Space)) {
            self.player.pause_resume();
        }

        handle_settings_input(ctx, &mut self.toast_manager, &mut self.waterfall, event);
        super::handle_pc_keyboard_to_midi_event(ctx, event);
        super::handle_mouse_to_midi_event(
            &mut self.keyboard,
            &mut self.mouse_to_midi_state,
            ctx,
            event,
        );

        if event.window_resized() || event.scale_factor_changed() {
            self.resize(ctx)
        }

        super::handle_nuon_window_event(&mut self.nuon, event, ctx);
    }

    fn handle_plugin_host_request(
        &mut self,
        ctx: &mut Context,
        request: neothesia_plugin_host::PluginHostRequest,
    ) -> bool {
        use neothesia_plugin_host::PluginHostRequest;

        match request {
            PluginHostRequest::PausePlayback { .. } => {
                self.player.pause();
                true
            }
            PluginHostRequest::ImportFile {
                plugin_id,
                request_id,
                filter_name,
                extensions,
            } => {
                let event_plugin_id = plugin_id.clone();
                let event_request_id = request_id.clone();
                let directory = last_opened_song_directory(ctx);
                self.futures.push(on_async(
                    import_plugin_file(filter_name, extensions, directory),
                    move |result, _scene, ctx| {
                        ctx.plugin_manager.dispatch_event_to(
                            &event_plugin_id,
                            &neothesia_plugin_host::api::PluginEvent::FileImportFinished {
                                request_id: event_request_id,
                                result,
                            },
                        );
                    },
                ));
                true
            }
            PluginHostRequest::ExportFile {
                plugin_id,
                request_id,
                suggested_file_name,
                data,
            } => {
                let event_plugin_id = plugin_id.clone();
                let event_request_id = request_id.clone();
                let directory = last_opened_song_directory(ctx);
                self.futures.push(on_async(
                    export_plugin_file(suggested_file_name, data, directory),
                    move |result, _scene, ctx| {
                        ctx.plugin_manager.dispatch_event_to(
                            &event_plugin_id,
                            &neothesia_plugin_host::api::PluginEvent::FileExportFinished {
                                request_id: event_request_id,
                                result,
                            },
                        );
                    },
                ));
                true
            }
            PluginHostRequest::WriteClipboardText { plugin_id, text } => {
                let thread = crate::utils::task::thread::spawn(
                    format!("plugin-clipboard-write-{plugin_id}"),
                    move || write_clipboard_text(text),
                );
                self.futures.push(on_async(
                    thread.join(),
                    move |result, _scene, _ctx| match result {
                        Ok(Ok(())) => {}
                        Ok(Err(message)) => {
                            log::warn!("failed to write plugin clipboard text: {message}")
                        }
                        Err(_) => log::warn!("plugin clipboard write thread panicked"),
                    },
                ));
                true
            }
            PluginHostRequest::ReadClipboardText {
                plugin_id,
                request_id,
            } => {
                let event_plugin_id = plugin_id.clone();
                let event_request_id = request_id.clone();
                let thread = crate::utils::task::thread::spawn(
                    format!("plugin-clipboard-read-{plugin_id}"),
                    read_clipboard_text,
                );
                self.futures
                    .push(on_async(thread.join(), move |result, _scene, ctx| {
                        let result = result.unwrap_or_else(|_| {
                            neothesia_plugin_host::api::PluginClipboardResult::Failed {
                                message: "clipboard read thread failed".into(),
                            }
                        });
                        ctx.plugin_manager.dispatch_event_to(
                            &event_plugin_id,
                            &neothesia_plugin_host::api::PluginEvent::ClipboardTextFinished {
                                request_id: event_request_id,
                                result,
                            },
                        );
                    }));
                true
            }
        }
    }

    fn midi_event(&mut self, _ctx: &mut Context, channel: u8, message: &MidiMessage) {
        self.player.user_midi_event(channel, message);
        self.keyboard.user_midi_event(message);
    }
}

fn plugin_key_name(key: &Key) -> String {
    match key {
        Key::Character(text) => text.as_str().to_lowercase(),
        Key::Named(named) => camel_to_snake_case(&format!("{named:?}")),
        Key::Dead(_) => "dead".into(),
        Key::Unidentified(_) => "unidentified".into(),
    }
}

fn camel_to_snake_case(value: &str) -> String {
    let mut out = String::new();
    for (index, ch) in value.chars().enumerate() {
        if ch.is_ascii_uppercase() {
            if index != 0 {
                out.push('_');
            }
            out.push(ch.to_ascii_lowercase());
        } else {
            out.push(ch.to_ascii_lowercase());
        }
    }
    out
}

fn last_opened_song_directory(ctx: &Context) -> Option<std::path::PathBuf> {
    ctx.config
        .last_opened_song()
        .and_then(|path| path.parent().map(std::path::Path::to_path_buf))
}

fn write_clipboard_text(text: String) -> Result<(), String> {
    let mut clipboard = arboard::Clipboard::new().map_err(|err| err.to_string())?;
    set_clipboard_text_platform(&mut clipboard, text).map_err(|err| err.to_string())
}

#[cfg(target_os = "linux")]
fn set_clipboard_text_platform(
    clipboard: &mut arboard::Clipboard,
    text: String,
) -> Result<(), arboard::Error> {
    use arboard::SetExtLinux;

    // Linux clipboard contents are served by their owner rather than stored in a
    // global OS object. Keep this already-background worker alive until another
    // clipboard owner replaces the text; otherwise copying inside Neothesia could
    // silently produce an empty clipboard for other applications.
    clipboard.set().wait().text(text)
}

#[cfg(not(target_os = "linux"))]
fn set_clipboard_text_platform(
    clipboard: &mut arboard::Clipboard,
    text: String,
) -> Result<(), arboard::Error> {
    clipboard.set_text(text)
}

fn read_clipboard_text() -> neothesia_plugin_host::api::PluginClipboardResult {
    use neothesia_plugin_host::api::PluginClipboardResult;

    let result = arboard::Clipboard::new()
        .map_err(|err| err.to_string())
        .and_then(|mut clipboard| clipboard.get_text().map_err(|err| err.to_string()));

    match result {
        Ok(content) if content.len() > neothesia_plugin_host::api::MAX_CLIPBOARD_TEXT_BYTES => {
            PluginClipboardResult::Failed {
                message: format!(
                    "clipboard text exceeds the {} byte plugin limit",
                    neothesia_plugin_host::api::MAX_CLIPBOARD_TEXT_BYTES
                ),
            }
        }
        Ok(content) => PluginClipboardResult::Loaded { content },
        Err(message) => PluginClipboardResult::Failed { message },
    }
}

async fn import_plugin_file(
    filter_name: String,
    extensions: Vec<String>,
    directory: Option<std::path::PathBuf>,
) -> neothesia_plugin_host::api::PluginImportResult {
    use neothesia_plugin_host::api::PluginImportResult;

    let extension_refs = extensions.iter().map(String::as_str).collect::<Vec<_>>();
    let mut dialog = rfd::AsyncFileDialog::new()
        .add_filter(&filter_name, &extension_refs)
        .set_title(format!("Import {filter_name}"));
    if let Some(directory) = directory {
        dialog = dialog.set_directory(directory);
    }

    let Some(file) = dialog.pick_file().await else {
        return PluginImportResult::Canceled;
    };

    let bytes = file.read().await;
    if bytes.len() > neothesia_plugin_host::MAX_PLUGIN_FILE_BYTES {
        return PluginImportResult::Failed {
            message: format!(
                "file exceeds the {} byte plugin import limit",
                neothesia_plugin_host::MAX_PLUGIN_FILE_BYTES
            ),
        };
    }

    match String::from_utf8(bytes) {
        Ok(content) => PluginImportResult::Loaded { content },
        Err(_) => PluginImportResult::Failed {
            message: "file is not valid UTF-8 text".into(),
        },
    }
}

async fn export_plugin_file(
    suggested_file_name: String,
    data: String,
    directory: Option<std::path::PathBuf>,
) -> neothesia_plugin_host::api::PluginExportResult {
    use neothesia_plugin_host::api::PluginExportResult;

    let mut dialog = rfd::AsyncFileDialog::new()
        .set_file_name(&suggested_file_name)
        .set_title("Export plugin data");
    if let Some(directory) = directory {
        dialog = dialog.set_directory(directory);
    }

    let Some(file) = dialog.save_file().await else {
        return PluginExportResult::Canceled;
    };

    match file.write(data.as_bytes()).await {
        Ok(()) => PluginExportResult::Saved,
        Err(err) => PluginExportResult::Failed {
            message: err.to_string(),
        },
    }
}

fn handle_settings_input(
    ctx: &mut Context,
    toast_manager: &mut ToastManager,
    waterfall: &mut WaterfallRenderer,
    event: &WindowEvent,
) {
    if event.key_released(Key::Named(NamedKey::ArrowUp))
        || event.key_released(Key::Named(NamedKey::ArrowDown))
    {
        let amount = if ctx.window_state.modifiers_state.shift_key() {
            0.5
        } else {
            0.1
        };

        if event.key_released(Key::Named(NamedKey::ArrowUp)) {
            ctx.config
                .set_speed_multiplier(ctx.config.speed_multiplier() + amount);
        } else {
            ctx.config
                .set_speed_multiplier(ctx.config.speed_multiplier() - amount);
        }

        toast_manager.speed_toast(ctx.config.speed_multiplier());
        return;
    }

    if event.key_released(Key::Named(NamedKey::PageUp))
        || event.key_released(Key::Named(NamedKey::PageDown))
    {
        let amount = if ctx.window_state.modifiers_state.shift_key() {
            500.0
        } else {
            100.0
        };

        if event.key_released(Key::Named(NamedKey::PageUp)) {
            ctx.config
                .set_animation_speed(ctx.config.animation_speed() + amount);
        } else {
            ctx.config
                .set_animation_speed(ctx.config.animation_speed() - amount);
        }

        waterfall
            .pipeline()
            .set_speed(&ctx.gpu.queue, ctx.config.animation_speed());
        toast_manager.animation_speed_toast(ctx.config.animation_speed());
        return;
    }

    if let Some(ch @ ("_" | "-" | "+" | "=")) = event.character_released() {
        let amount = if ctx.window_state.modifiers_state.shift_key() {
            0.1
        } else {
            0.01
        };

        if matches!(ch, "-" | "_") {
            ctx.config
                .set_animation_offset(ctx.config.animation_offset() - amount);
        } else {
            ctx.config
                .set_animation_offset(ctx.config.animation_offset() + amount);
        }

        toast_manager.offset_toast(ctx.config.animation_offset());
    }
}
