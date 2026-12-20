use midi_file::MidiNote;
use neothesia_plugin_host::api::{
    NoteGeometry, NoteHit, PluginNote, PluginTrack, SongSummary, VisibleNote,
};

use crate::song::Song;

pub fn song_key(file: &midi_file::MidiFile) -> String {
    if let Some(hash) = &file.content_hash {
        format!("sha256:{hash}")
    } else {
        // MIDI files constructed directly from parsed SMF data do not have source
        // bytes to hash. This fallback is weaker, but still deterministic.
        format!("name:{}", file.name)
    }
}

pub fn song_summary(song: &Song) -> SongSummary {
    let file = &song.file;
    let tracks = file
        .tracks
        .iter()
        .map(|track| PluginTrack {
            track_id: track.track_id,
            track_color_id: track.track_color_id,
            note_count: track.notes.len(),
            has_drums: track.has_drums,
            has_other_than_drums: track.has_other_than_drums,
        })
        .collect();

    let notes = file
        .tracks
        .iter()
        .flat_map(|track| track.notes.iter())
        .map(|note| PluginNote {
            note_id: note.id,
            track_id: note.track_id,
            track_color_id: note.track_color_id,
            channel: note.channel,
            note: note.note,
            velocity: note.velocity,
            start_ms: note.start.as_secs_f64() * 1000.0,
            end_ms: note.end.as_secs_f64() * 1000.0,
            duration_ms: note.duration.as_secs_f64() * 1000.0,
            start_ns: note.start.as_nanos() as u64,
            end_ns: note.end.as_nanos() as u64,
            duration_ns: note.duration.as_nanos() as u64,
        })
        .collect();

    SongSummary {
        name: file.name.clone(),
        song_key: song_key(file),
        content_hash: file.content_hash.clone(),
        track_count: file.tracks.len(),
        note_count: file.tracks.iter().map(|track| track.notes.len()).sum(),
        duration_ms: file
            .tracks
            .iter()
            .flat_map(|track| track.notes.iter())
            .map(|note| note.end.as_millis() as u64)
            .max()
            .unwrap_or_default(),
        tracks,
        notes,
        plugin_data: None,
    }
}

/// Compute the same logical rectangle that the waterfall shader renders for a note.
/// `time` is the waterfall time passed to the shader, including animation offset.
pub fn note_geometry(
    note: &MidiNote,
    layout: &piano_layout::KeyboardLayout,
    viewport_height: f32,
    animation_speed: f32,
    scale_factor: f32,
    time: f32,
) -> Option<NoteGeometry> {
    if !layout.range.contains(note.note) || note.channel == 9 {
        return None;
    }

    let range_start = layout.range.start() as usize;
    let key = &layout.keys[note.note as usize - range_start];

    // Mirrors WaterfallRenderer::resize: very short notes have a minimum visual
    // duration, and 0.01 seconds are removed to create a small gap between neighbors.
    let visual_duration = if note.duration.as_secs_f32() >= 0.1 {
        note.duration.as_secs_f32()
    } else {
        0.1
    } - 0.01;

    let width = key.width() - 1.0;
    let height = visual_duration * animation_speed.abs() / scale_factor;
    let keyboard_y = viewport_height - viewport_height / 5.0;

    let mut y = keyboard_y;
    if animation_speed > 0.0 {
        // Positive speed means notes fall downward, so the shader positions the
        // rectangle upward by its height before applying the time offset.
        y -= height;
    }
    y -= (note.start.as_secs_f32() - time) * animation_speed / scale_factor;

    let leading_y = if animation_speed >= 0.0 {
        y + height
    } else {
        y
    };

    Some(NoteGeometry {
        x: key.x(),
        y,
        width,
        height,
        center_x: key.x() + width / 2.0,
        leading_y,
    })
}

pub fn waterfall_time_at_y(
    viewport_height: f32,
    animation_speed: f32,
    scale_factor: f32,
    time: f32,
    y: f32,
) -> f64 {
    let speed = animation_speed / scale_factor;
    if speed.abs() <= f32::EPSILON {
        return time as f64;
    }
    let keyboard_y = viewport_height - viewport_height / 5.0;
    time as f64 + ((keyboard_y - y) / speed) as f64
}

pub fn visible_notes(
    notes: &[MidiNote],
    layout: &piano_layout::KeyboardLayout,
    viewport_height: f32,
    animation_speed: f32,
    scale_factor: f32,
    time: f32,
) -> Vec<VisibleNote> {
    let keyboard_y = viewport_height - viewport_height / 5.0;

    notes
        .iter()
        .filter_map(|note| {
            let geometry = note_geometry(
                note,
                layout,
                viewport_height,
                animation_speed,
                scale_factor,
                time,
            )?;

            // Keep notes intersecting the waterfall region. The waterfall itself is
            // clipped by the keyboard because it is rendered underneath it.
            if geometry.y + geometry.height < 0.0 || geometry.y > keyboard_y {
                return None;
            }

            Some(VisibleNote {
                note_id: note.id,
                track_id: note.track_id,
                note: note.note,
                geometry,
            })
        })
        .collect()
}

/// Return the topmost rendered note under a logical pointer position.
/// `notes` must be in waterfall draw order; iteration is therefore reversed.
pub fn hit_test_note(
    notes: &[MidiNote],
    layout: &piano_layout::KeyboardLayout,
    viewport_height: f32,
    animation_speed: f32,
    scale_factor: f32,
    time: f32,
    pointer: (f32, f32),
) -> Option<NoteHit> {
    let (x, y) = pointer;
    notes.iter().rev().find_map(|note| {
        let geometry = note_geometry(
            note,
            layout,
            viewport_height,
            animation_speed,
            scale_factor,
            time,
        )?;

        if x >= geometry.x
            && x <= geometry.x + geometry.width
            && y >= geometry.y
            && y <= geometry.y + geometry.height
        {
            Some(NoteHit {
                note_id: note.id,
                track_id: note.track_id,
                note: note.note,
                geometry,
            })
        } else {
            None
        }
    })
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    fn layout() -> piano_layout::KeyboardLayout {
        piano_layout::KeyboardLayout::from_range(
            piano_layout::Sizing::new(10.0, 200.0),
            piano_layout::KeyboardRange::standard_88_keys(),
        )
    }

    fn note(start: f32, duration: f32, pitch: u8, channel: u8) -> MidiNote {
        let start = Duration::from_secs_f32(start);
        let duration = Duration::from_secs_f32(duration);
        MidiNote {
            id: 7,
            start,
            end: start + duration,
            duration,
            note: pitch,
            velocity: 100,
            channel,
            track_id: 2,
            track_color_id: 0,
        }
    }

    #[test]
    fn geometry_matches_positive_speed_waterfall_math() {
        let layout = layout();
        let note = note(2.0, 1.0, 60, 0);

        // viewport 1000 -> keyboard_y 800; visual duration 0.99 -> height 396.
        // At time 1: y = 800 - 396 - (2 - 1) * 400 = 4.
        let geometry = note_geometry(&note, &layout, 1000.0, 400.0, 1.0, 1.0).unwrap();
        assert!((geometry.height - 396.0).abs() < 0.001);
        assert!((geometry.y - 4.0).abs() < 0.001);
        assert!((geometry.leading_y - 400.0).abs() < 0.001);

        // At note start, the leading/bottom edge reaches the keyboard exactly.
        let geometry = note_geometry(&note, &layout, 1000.0, 400.0, 1.0, 2.0).unwrap();
        assert!((geometry.leading_y - 800.0).abs() < 0.001);
    }

    #[test]
    fn inverse_waterfall_time_matches_vertical_timeline_math() {
        assert!((waterfall_time_at_y(1000.0, 400.0, 1.0, 2.0, 400.0) - 3.0).abs() < 0.001);
        assert!((waterfall_time_at_y(1000.0, 400.0, 1.0, 2.0, 800.0) - 2.0).abs() < 0.001);
        assert!((waterfall_time_at_y(1000.0, -400.0, 1.0, 2.0, 400.0) - 1.0).abs() < 0.001);
        assert!((waterfall_time_at_y(500.0, 400.0, 2.0, 2.0, 200.0) - 3.0).abs() < 0.001);
    }

    #[test]
    fn scale_factor_converts_shader_speed_to_logical_geometry() {
        let layout = layout();
        let note = note(2.0, 1.0, 60, 0);
        let scale_one = note_geometry(&note, &layout, 1000.0, 400.0, 1.0, 1.0).unwrap();
        let scale_two = note_geometry(&note, &layout, 500.0, 400.0, 2.0, 1.0).unwrap();

        // In a 500 logical-pixel-high viewport at scale 2, keyboard_y is 400 logical
        // pixels and logical note motion is shader speed divided by two.
        assert!((scale_two.height - 198.0).abs() < 0.001);
        assert!((scale_two.y - 2.0).abs() < 0.001);
        assert!((scale_one.width - scale_two.width).abs() > 0.0 || scale_two.width > 0.0);
    }

    #[test]
    fn hit_testing_uses_topmost_reverse_draw_order() {
        let layout = layout();
        let mut first = note(2.0, 1.0, 60, 0);
        first.id = 1;
        first.track_id = 0;
        let mut second = note(2.0, 1.0, 60, 0);
        second.id = 2;
        second.track_id = 1;

        let notes = vec![first, second];
        let geometry = note_geometry(&notes[1], &layout, 1000.0, 400.0, 1.0, 1.5).unwrap();
        let hit = hit_test_note(
            &notes,
            &layout,
            1000.0,
            400.0,
            1.0,
            1.5,
            (geometry.center_x, geometry.y + geometry.height / 2.0),
        )
        .unwrap();

        assert_eq!((hit.track_id, hit.note_id), (1, 2));
    }

    #[test]
    fn visible_notes_include_notes_already_crossing_the_waterfall() {
        let layout = layout();
        let note = note(2.0, 1.0, 60, 0);
        let notes = vec![note];

        let visible = visible_notes(&notes, &layout, 1000.0, 400.0, 1.0, 2.5);
        assert_eq!(visible.len(), 1);
        let geometry = visible[0].geometry;
        assert!(geometry.y < 800.0);
        assert!(geometry.y + geometry.height > 800.0);
    }

    #[test]
    fn percussion_and_out_of_range_notes_have_no_waterfall_geometry() {
        let layout = layout();
        assert!(note_geometry(&note(0.0, 1.0, 60, 9), &layout, 1000.0, 400.0, 1.0, 0.0).is_none());
        assert!(note_geometry(&note(0.0, 1.0, 20, 0), &layout, 1000.0, 400.0, 1.0, 0.0).is_none());
    }
}
