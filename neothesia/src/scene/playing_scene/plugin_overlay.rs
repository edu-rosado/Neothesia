use std::collections::HashMap;

use neothesia_core::{
    Rect,
    render::{QuadInstance, QuadRenderer, TextAlign, TextRenderer, glyphon},
};
use neothesia_plugin_host::api::{OverlayAlign, OverlayCommand};
use wgpu_jumpstart::Color;

use crate::context::Context;

/// Renderer for declarative plugin overlay commands in waterfall space.
///
/// This is deliberately independent from Nuon: Nuon represents interactive UI and
/// renders above the playing scene, while plugin note overlays must render above
/// the waterfall but below the keyboard and top bar.
pub struct PluginOverlayRenderer {
    quads: QuadRenderer,
    text: TextRenderer,
    text_buffers: HashMap<TextBufferKey, glyphon::Buffer>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct TextBufferKey {
    text: String,
    font_size_bits: u32,
    width_bits: u32,
    wrap: bool,
    color: [u8; 4],
}

impl PluginOverlayRenderer {
    pub fn new(ctx: &Context) -> Self {
        Self {
            quads: ctx.quad_renderer_factory.new_renderer(),
            text: ctx.text_renderer_factory.new_renderer(),
            text_buffers: HashMap::new(),
        }
    }

    pub fn update(&mut self, ctx: &Context, commands: &[OverlayCommand], keyboard_top: f32) {
        self.quads.clear();

        let scale = ctx.window_state.scale_factor as f32;
        let scissor_width = (ctx.window_state.logical_size.width * scale)
            .round()
            .max(0.0) as u32;
        let scissor_height = (keyboard_top * scale).round().max(0.0) as u32;

        if scissor_width == 0 || scissor_height == 0 {
            self.quads.prepare();
            self.text.update(ctx.window_state.physical_size, scale);
            return;
        }

        let scissor = Rect::new((0, 0).into(), (scissor_width, scissor_height).into());
        self.quads.set_scissor_rect(scissor);
        self.text.set_scissor_rect(scissor);

        // Quads are intentionally rendered below all overlay text. Keeping this
        // simple ordering contract avoids exposing z-index or GPU layer complexity
        // in the current plugin API.
        for command in commands {
            if let OverlayCommand::Rect {
                x,
                y,
                width,
                height,
                color,
                corner_radius,
            } = command
            {
                self.quads.push(QuadInstance {
                    position: [*x, *y],
                    size: [*width, *height],
                    color: rgba8_to_linear(*color),
                    border_radius: [*corner_radius; 4],
                    border_color: [0.0; 4],
                    border_width: 0.0,
                });
            }
        }

        for command in commands {
            if let OverlayCommand::Text {
                x,
                y,
                width,
                height,
                text,
                font_size,
                color,
                horizontal_align,
                vertical_align,
                wrap,
            } = command
            {
                // Finger-number-style plugins typically repeat a very small set of strings
                // many times per frame. Cache shaped glyph buffers so plugin overlays do
                // not pay text-shaping costs for every note on every frame. The cache is
                // capped because overlay text is otherwise arbitrary plugin-controlled input.
                if self.text_buffers.len() >= 512 {
                    self.text_buffers.clear();
                }
                let key = TextBufferKey {
                    text: text.clone(),
                    font_size_bits: font_size.to_bits(),
                    width_bits: if *wrap { width.to_bits() } else { 0 },
                    wrap: *wrap,
                    color: *color,
                };
                let buffer = self
                    .text_buffers
                    .entry(key)
                    .or_insert_with(|| {
                        let attrs = glyphon::Attrs::new()
                            .family(glyphon::Family::SansSerif)
                            .color(glyphon::Color::rgba(color[0], color[1], color[2], color[3]));
                        TextRenderer::gen_buffer_with_attr_and_width(
                            *font_size,
                            text,
                            attrs,
                            wrap.then_some(*width),
                        )
                    })
                    .clone();
                self.text.queue_buffer_auto_layout(
                    Rect::new((*x, *y).into(), (*width, *height).into()),
                    text_align(*horizontal_align),
                    text_align(*vertical_align),
                    buffer,
                );
            }
        }

        self.quads.prepare();
        self.text.update(ctx.window_state.physical_size, scale);
    }

    pub fn render<'rpass>(&'rpass mut self, render_pass: &mut wgpu_jumpstart::RenderPass<'rpass>) {
        self.quads.render(render_pass);
        self.text.render(render_pass);
    }
}

fn text_align(align: OverlayAlign) -> TextAlign {
    match align {
        OverlayAlign::Start => TextAlign::Start,
        OverlayAlign::Center => TextAlign::Center,
        OverlayAlign::End => TextAlign::End,
    }
}

fn rgba8_to_linear(color: [u8; 4]) -> [f32; 4] {
    Color::new(
        color[0] as f32 / 255.0,
        color[1] as f32 / 255.0,
        color[2] as f32 / 255.0,
        color[3] as f32 / 255.0,
    )
    .into_linear_rgba()
}
