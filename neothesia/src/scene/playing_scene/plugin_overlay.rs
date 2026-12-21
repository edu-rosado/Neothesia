use std::{collections::HashMap, time::Instant};

use neothesia_core::{
    Rect,
    render::{QuadInstance, QuadRenderer, TextAlign, TextRenderer, glyphon},
};
use neothesia_plugin_host::api::{OverlayAlign, OverlayCaret, OverlayCommand};
use wgpu_jumpstart::Color;

use crate::context::Context;

/// Renderer for declarative plugin overlay commands in waterfall space.
///
/// This is deliberately independent from Nuon: Nuon represents interactive UI and
/// renders above the playing scene, while plugin note overlays must render above
/// the waterfall but below the keyboard and top bar. Ordinary annotation overlays
/// are drawn first. The separate UI plane is then drawn above annotations from all
/// plugins so temporary plugin popups and menus are not obscured by note labels.
pub struct PluginOverlayRenderer {
    content: OverlayPlaneRenderer,
    ui: OverlayPlaneRenderer,
}

impl PluginOverlayRenderer {
    pub fn new(ctx: &Context) -> Self {
        Self {
            content: OverlayPlaneRenderer::new(ctx),
            ui: OverlayPlaneRenderer::new(ctx),
        }
    }

    pub fn update(
        &mut self,
        ctx: &Context,
        content_commands: &[OverlayCommand],
        ui_commands: &[OverlayCommand],
        keyboard_top: f32,
    ) {
        let scale = ctx.window_state.scale_factor as f32;
        let scissor_width = (ctx.window_state.logical_size.width * scale)
            .round()
            .max(0.0) as u32;
        let scissor_height = (keyboard_top * scale).round().max(0.0) as u32;

        let scissor = if scissor_width == 0 || scissor_height == 0 {
            Rect::zero()
        } else {
            Rect::new((0, 0).into(), (scissor_width, scissor_height).into())
        };

        self.content.update(ctx, content_commands, scissor);
        self.ui.update(ctx, ui_commands, scissor);
    }

    pub fn render<'rpass>(&'rpass mut self, render_pass: &mut wgpu_jumpstart::RenderPass<'rpass>) {
        self.content.render(render_pass);
        self.ui.render(render_pass);
    }
}

struct OverlayPlaneRenderer {
    quads: QuadRenderer,
    text: TextRenderer,
    carets: QuadRenderer,
    text_buffers: HashMap<TextBufferKey, glyphon::Buffer>,
    caret_epoch: Instant,
}

impl OverlayPlaneRenderer {
    fn new(ctx: &Context) -> Self {
        Self {
            quads: ctx.quad_renderer_factory.new_renderer(),
            text: ctx.text_renderer_factory.new_renderer(),
            carets: ctx.quad_renderer_factory.new_renderer(),
            text_buffers: HashMap::new(),
            caret_epoch: Instant::now(),
        }
    }

    fn update(&mut self, ctx: &Context, commands: &[OverlayCommand], scissor: Rect<u32>) {
        self.quads.clear();
        self.carets.clear();
        self.quads.set_scissor_rect(scissor);
        self.carets.set_scissor_rect(scissor);
        self.text.set_scissor_rect(scissor);

        // Quads are intentionally rendered below overlay text within this plane.
        // Carets use a separate foreground quad batch so they remain visible at
        // insertion boundaries instead of being hidden behind adjacent glyphs.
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
                scroll_y,
                caret,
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

                let rect = Rect::new((*x, *y).into(), (*width, *height).into());
                let (_, text_height) = TextRenderer::measure(&buffer);
                let scroll_offset = clamped_text_scroll(*scroll_y, text_height, rect.height());
                let (text_left, text_top) = self.text.queue_buffer_auto_layout_with_offset(
                    rect,
                    text_align(*horizontal_align),
                    text_align(*vertical_align),
                    buffer.clone(),
                    scroll_offset,
                );

                if let Some(caret) = caret {
                    self.queue_caret(&buffer, text, *caret, text_left, text_top, rect);
                }
            }
        }

        self.quads.prepare();
        self.carets.prepare();
        self.text.update(
            ctx.window_state.physical_size,
            ctx.window_state.scale_factor as f32,
        );
    }

    fn queue_caret(
        &mut self,
        buffer: &glyphon::Buffer,
        text: &str,
        caret: OverlayCaret,
        text_left: f32,
        text_top: f32,
        rect: Rect,
    ) {
        // A normal desktop caret is visible slightly longer than it is hidden.
        // Use wall-clock time rather than playback time so it keeps blinking while paused.
        let blink_ms = self.caret_epoch.elapsed().as_millis() % 1060;
        if blink_ms >= 640 {
            return;
        }

        let Some((relative_x, relative_y, line_height)) =
            caret_position(buffer, text, caret.byte_index)
        else {
            return;
        };

        let x = text_left + relative_x;
        let y = text_top + relative_y;
        let height = line_height.max(1.0);
        let rect_left = rect.origin.x;
        let rect_top = rect.origin.y;
        let rect_right = rect.origin.x + rect.width();
        let rect_bottom = rect.origin.y + rect.height();

        if x < rect_left - 2.0 || x > rect_right + 2.0 || y >= rect_bottom || y + height <= rect_top
        {
            return;
        }

        let clipped_top = y.max(rect_top);
        let clipped_bottom = (y + height).min(rect_bottom);
        if clipped_bottom <= clipped_top {
            return;
        }

        self.carets.push(QuadInstance {
            position: [x - 0.75, clipped_top],
            size: [1.5, clipped_bottom - clipped_top],
            color: rgba8_to_linear(caret.color),
            border_radius: [0.75; 4],
            border_color: [0.0; 4],
            border_width: 0.0,
        });
    }

    fn render<'rpass>(&'rpass self, render_pass: &mut wgpu_jumpstart::RenderPass<'rpass>) {
        self.quads.render(render_pass);
        self.text.render(render_pass);
        self.carets.render(render_pass);
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct TextBufferKey {
    text: String,
    font_size_bits: u32,
    width_bits: u32,
    wrap: bool,
    color: [u8; 4],
}

fn clamped_text_scroll(scroll_y: f32, content_height: f32, viewport_height: f32) -> f32 {
    let max_scroll = (content_height - viewport_height).max(0.0);
    scroll_y.clamp(0.0, max_scroll)
}

/// Convert a byte index in the original multiline string into cosmic-text's
/// logical `(line, byte-in-line)` cursor representation. A byte index exactly at
/// a newline remains at the end of the preceding line; the following byte index
/// is the start of the next line.
fn cursor_for_byte_index(text: &str, byte_index: usize) -> glyphon::Cursor {
    let mut remaining = byte_index;
    for (line, line_text) in text.split('\n').enumerate() {
        if remaining <= line_text.len() {
            return glyphon::Cursor::new(line, remaining);
        }
        remaining = remaining.saturating_sub(line_text.len() + 1);
    }

    glyphon::Cursor::new(0, 0)
}

/// Return `(x, top, line_height)` relative to the text buffer origin. When a
/// cursor lies exactly at a word-wrap boundary, prefer the visual line where it
/// starts a glyph over the preceding visual line where that same byte is the end.
fn caret_position(
    buffer: &glyphon::Buffer,
    text: &str,
    byte_index: usize,
) -> Option<(f32, f32, f32)> {
    let cursor = cursor_for_byte_index(text, byte_index);
    let mut fallback = None;

    for run in buffer.layout_runs().filter(|run| run.line_i == cursor.line) {
        let starts_glyph = run.glyphs.iter().any(|glyph| glyph.start == cursor.index);
        let position = run
            .cursor_position(&cursor)
            .map(|x| (x, run.line_top, run.line_height));
        if starts_glyph && let Some(position) = position {
            return Some(position);
        }
        if fallback.is_none() {
            fallback = position;
        }
    }

    fallback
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn byte_cursor_respects_newline_boundaries() {
        let text = "ab\ncd\n";

        assert_eq!(cursor_for_byte_index(text, 0), glyphon::Cursor::new(0, 0));
        assert_eq!(cursor_for_byte_index(text, 2), glyphon::Cursor::new(0, 2));
        assert_eq!(cursor_for_byte_index(text, 3), glyphon::Cursor::new(1, 0));
        assert_eq!(cursor_for_byte_index(text, 5), glyphon::Cursor::new(1, 2));
        assert_eq!(cursor_for_byte_index(text, 6), glyphon::Cursor::new(2, 0));
    }

    #[test]
    fn byte_cursor_handles_unicode_bytes_within_lines() {
        let text = "é🎹\nxyz";
        let after_emoji = "é🎹".len();

        assert_eq!(
            cursor_for_byte_index(text, after_emoji),
            glyphon::Cursor::new(0, after_emoji)
        );
        assert_eq!(
            cursor_for_byte_index(text, after_emoji + 1),
            glyphon::Cursor::new(1, 0)
        );
    }
    #[test]
    fn caret_can_be_positioned_on_empty_trailing_line() {
        let buffer = TextRenderer::gen_buffer_with_attr_and_width(
            14.0,
            "ab\n",
            glyphon::Attrs::new().family(glyphon::Family::SansSerif),
            Some(100.0),
        );

        assert!(
            caret_position(&buffer, "ab\n", 3).is_some(),
            "cosmic text should retain the empty trailing logical line"
        );
    }
    #[test]
    fn text_scroll_is_clamped_to_shaped_content_bounds() {
        assert_eq!(clamped_text_scroll(50.0, 200.0, 100.0), 50.0);
        assert_eq!(clamped_text_scroll(150.0, 200.0, 100.0), 100.0);
        assert_eq!(clamped_text_scroll(-10.0, 200.0, 100.0), 0.0);
        assert_eq!(clamped_text_scroll(30.0, 80.0, 100.0), 0.0);
    }
}
