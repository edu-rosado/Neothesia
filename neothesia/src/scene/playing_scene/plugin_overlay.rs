use std::{collections::HashMap, time::Instant};

use neothesia_core::{
    Rect,
    render::{QuadInstance, QuadRenderer, TextAlign, TextRenderer, glyphon},
};
use neothesia_plugin_host::api::{OverlayAlign, OverlayCaret, OverlayCommand, OverlaySelection};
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
    selections: QuadRenderer,
    text_buffers: HashMap<TextBufferKey, glyphon::Buffer>,
    caret_epoch: Instant,
}

impl OverlayPlaneRenderer {
    fn new(ctx: &Context) -> Self {
        Self {
            quads: ctx.quad_renderer_factory.new_renderer(),
            text: ctx.text_renderer_factory.new_renderer(),
            carets: ctx.quad_renderer_factory.new_renderer(),
            selections: ctx.quad_renderer_factory.new_renderer(),
            text_buffers: HashMap::new(),
            caret_epoch: Instant::now(),
        }
    }

    fn update(&mut self, ctx: &Context, commands: &[OverlayCommand], scissor: Rect<u32>) {
        self.quads.clear();
        self.carets.clear();
        self.selections.clear();
        self.quads.set_scissor_rect(scissor);
        self.carets.set_scissor_rect(scissor);
        self.selections.set_scissor_rect(scissor);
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
                selection,
                caret,
                ..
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
                let scroll_offset = effective_text_scroll(&buffer, text, rect, *scroll_y, *caret);
                let (text_left, text_top) = self.text.queue_buffer_auto_layout_with_offset(
                    rect,
                    text_align(*horizontal_align),
                    text_align(*vertical_align),
                    buffer.clone(),
                    scroll_offset,
                );

                if let Some(selection) = selection {
                    self.queue_selection(&buffer, text, *selection, text_left, text_top, rect);
                }
                if let Some(caret) = caret {
                    self.queue_caret(&buffer, text, *caret, text_left, text_top, rect);
                }
            }
        }

        self.quads.prepare();
        self.selections.prepare();
        self.carets.prepare();
        self.text.update(
            ctx.window_state.physical_size,
            ctx.window_state.scale_factor as f32,
        );
    }

    fn queue_selection(
        &mut self,
        buffer: &glyphon::Buffer,
        text: &str,
        selection: OverlaySelection,
        text_left: f32,
        text_top: f32,
        rect: Rect,
    ) {
        if selection.start == selection.end {
            return;
        }

        let (start, end) = if selection.start <= selection.end {
            (selection.start, selection.end)
        } else {
            (selection.end, selection.start)
        };
        let cursor_start = cursor_for_byte_index(text, start);
        let cursor_end = cursor_for_byte_index(text, end);
        let rect_left = rect.origin.x;
        let rect_top = rect.origin.y;
        let rect_right = rect.origin.x + rect.width();
        let rect_bottom = rect.origin.y + rect.height();

        for run in buffer
            .layout_runs()
            .filter(|run| run.line_i >= cursor_start.line && run.line_i <= cursor_end.line)
        {
            for (relative_x, width) in run.highlight(cursor_start, cursor_end) {
                let x = text_left + relative_x;
                let y = text_top + run.line_top;
                let height = run.line_height.max(1.0);
                let clipped_left = x.max(rect_left);
                let clipped_right = (x + width).min(rect_right);
                let clipped_top = y.max(rect_top);
                let clipped_bottom = (y + height).min(rect_bottom);
                if clipped_right <= clipped_left || clipped_bottom <= clipped_top {
                    continue;
                }

                self.selections.push(QuadInstance {
                    position: [clipped_left, clipped_top],
                    size: [clipped_right - clipped_left, clipped_bottom - clipped_top],
                    color: rgba8_to_linear(selection.color),
                    border_radius: [0.0; 4],
                    border_color: [0.0; 4],
                    border_width: 0.0,
                });
            }
        }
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
        self.selections.render(render_pass);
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

/// Calculate the effective vertical scroll offset. API v7 caret-follow mode uses
/// the host's exact shaped layout to expose the caret as soon as it crosses the
/// visible edge; there is intentionally no half-viewport or next-line delay.
fn effective_text_scroll(
    buffer: &glyphon::Buffer,
    text: &str,
    rect: Rect,
    requested_scroll: f32,
    caret: Option<OverlayCaret>,
) -> f32 {
    let (_, content_height) = TextRenderer::measure(buffer);
    let viewport_height = rect.height();
    let mut scroll = clamped_text_scroll(requested_scroll, content_height, viewport_height);

    if let Some(caret) = caret
        && caret.follow
        && let Some((_, caret_y, line_height)) = caret_position(buffer, text, caret.byte_index)
    {
        if caret_y < scroll {
            scroll = caret_y;
        }
        let caret_bottom = caret_y + line_height.max(1.0);
        let viewport_bottom = scroll + viewport_height;
        if caret_bottom > viewport_bottom {
            scroll = caret_bottom - viewport_height;
        }
        scroll = clamped_text_scroll(scroll, content_height, viewport_height);
    }

    scroll
}

fn overlay_text_origin(
    buffer: &glyphon::Buffer,
    rect: Rect,
    horizontal: OverlayAlign,
    vertical: OverlayAlign,
    scroll_offset: f32,
) -> (f32, f32) {
    let (text_w, text_h) = TextRenderer::measure(buffer);
    let x = match horizontal {
        OverlayAlign::Start => rect.origin.x,
        OverlayAlign::Center => rect.origin.x + rect.width() / 2.0 - text_w / 2.0,
        OverlayAlign::End => rect.origin.x + rect.width() - text_w,
    };
    let y = match vertical {
        OverlayAlign::Start => rect.origin.y,
        OverlayAlign::Center => rect.origin.y + rect.height() / 2.0 - text_h / 2.0,
        OverlayAlign::End => rect.origin.y + rect.height() - text_h,
    } - scroll_offset;
    (x, y)
}

fn byte_index_for_cursor(text: &str, cursor: glyphon::Cursor) -> usize {
    let mut base = 0;
    for (line, line_text) in text.split('\n').enumerate() {
        if line == cursor.line {
            return base + cursor.index.min(line_text.len());
        }
        base += line_text.len() + 1;
    }
    text.len()
}

/// Convert a logical viewport position into a byte index for an interactive overlay
/// text command. This uses the same shaping, wrapping, alignment, and effective
/// scrolling calculations as the renderer. When `clamp_to_rect` is true the position
/// is clamped to the command rectangle, which lets an active drag continue outside
/// the text without losing the insertion point.
pub fn overlay_text_byte_index(
    command: &OverlayCommand,
    x: f32,
    y: f32,
    clamp_to_rect: bool,
) -> Option<usize> {
    let OverlayCommand::Text {
        x: rect_x,
        y: rect_y,
        width,
        height,
        text,
        font_size,
        horizontal_align,
        vertical_align,
        wrap,
        scroll_y,
        caret,
        ..
    } = command
    else {
        return None;
    };

    let rect = Rect::new((*rect_x, *rect_y).into(), (*width, *height).into());
    let left = rect.origin.x;
    let top = rect.origin.y;
    let right = rect.origin.x + rect.width();
    let bottom = rect.origin.y + rect.height();
    if !clamp_to_rect && (x < left || x >= right || y < top || y >= bottom) {
        return None;
    }

    let attrs = glyphon::Attrs::new().family(glyphon::Family::SansSerif);
    let buffer = TextRenderer::gen_buffer_with_attr_and_width(
        *font_size,
        text,
        attrs,
        wrap.then_some(*width),
    );
    let scroll_offset = effective_text_scroll(&buffer, text, rect, *scroll_y, *caret);
    let (text_left, text_top) = overlay_text_origin(
        &buffer,
        rect,
        *horizontal_align,
        *vertical_align,
        scroll_offset,
    );

    let hit_x = if clamp_to_rect {
        x.clamp(left, (right - 0.001).max(left))
    } else {
        x
    } - text_left;
    let hit_y = if clamp_to_rect {
        y.clamp(top, (bottom - 0.001).max(top))
    } else {
        y
    } - text_top;
    let cursor = buffer.hit(hit_x, hit_y)?;
    Some(byte_index_for_cursor(text, cursor))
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

    #[test]
    fn byte_index_for_cursor_round_trips_multiline_unicode_text() {
        let text = "é🎹\nabc\n";
        for byte_index in 0..=text.len() {
            if !text.is_char_boundary(byte_index) {
                continue;
            }
            assert_eq!(
                byte_index_for_cursor(text, cursor_for_byte_index(text, byte_index)),
                byte_index,
                "byte index {byte_index} should round-trip"
            );
        }
    }

    #[test]
    fn caret_follow_scroll_reveals_caret_as_soon_as_it_overflows() {
        let text = "line one\nline two\nline three\nline four\nline five";
        let buffer = TextRenderer::gen_buffer_with_attr_and_width(
            14.0,
            text,
            glyphon::Attrs::new().family(glyphon::Family::SansSerif),
            Some(200.0),
        );
        let rect = Rect::new((0.0, 0.0).into(), (200.0, 42.0).into());
        let caret = OverlayCaret {
            byte_index: text.len(),
            color: [255; 4],
            follow: true,
        };
        let scroll = effective_text_scroll(&buffer, text, rect, 0.0, Some(caret));
        let (_, caret_y, line_height) = caret_position(&buffer, text, text.len()).unwrap();

        assert!(scroll > 0.0);
        assert!(caret_y >= scroll);
        assert!(caret_y + line_height <= scroll + rect.height() + 0.01);
    }

    #[test]
    fn exact_overlay_hit_testing_accounts_for_scroll_offset() {
        let command = OverlayCommand::Text {
            x: 100.0,
            y: 100.0,
            width: 200.0,
            height: 40.0,
            text: "line one\nline two\nline three\nline four\nline five".into(),
            font_size: 14.0,
            color: [255; 4],
            horizontal_align: OverlayAlign::Start,
            vertical_align: OverlayAlign::Start,
            wrap: true,
            scroll_y: 0.0,
            selection: None,
            caret: None,
            text_id: Some("body".into()),
        };

        assert_eq!(
            overlay_text_byte_index(&command, 99.0, 110.0, false),
            None,
            "positions outside the clipping rectangle must not hit"
        );
        let first = overlay_text_byte_index(&command, 100.0, 100.0, false).unwrap();
        assert!(first <= "line one".len());

        let scrolled = OverlayCommand::Text {
            x: 100.0,
            y: 100.0,
            width: 200.0,
            height: 40.0,
            text: "line one\nline two\nline three\nline four\nline five".into(),
            font_size: 14.0,
            color: [255; 4],
            horizontal_align: OverlayAlign::Start,
            vertical_align: OverlayAlign::Start,
            wrap: true,
            scroll_y: 18.0,
            selection: None,
            caret: None,
            text_id: Some("body".into()),
        };
        let scrolled_hit = overlay_text_byte_index(&scrolled, 100.0, 100.0, false).unwrap();
        assert!(
            scrolled_hit > first,
            "scrolling upward should make a later byte visible at the same viewport point"
        );
    }

    #[test]
    fn selection_highlight_produces_spans_for_shaped_text() {
        let text = "hello world";
        let buffer = TextRenderer::gen_buffer_with_attr_and_width(
            14.0,
            text,
            glyphon::Attrs::new().family(glyphon::Family::SansSerif),
            Some(200.0),
        );
        let start = cursor_for_byte_index(text, 1);
        let end = cursor_for_byte_index(text, 5);
        let spans = buffer
            .layout_runs()
            .flat_map(|run| run.highlight(start, end).collect::<Vec<_>>())
            .collect::<Vec<_>>();
        assert!(!spans.is_empty());
        assert!(spans.iter().all(|(_, width)| *width > 0.0));
    }
}
