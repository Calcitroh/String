//! Lyrics timing per song. Synced lyrics are sometimes timed for another release of the song, one with a longer
//! or shorter lead-in, so every line comes early or late by the same amount. The person moves them by ear in the
//! Lyrics header (‹ ›, or `,` and `.`), and String keeps that song's shift in state.json `lyricsShift`
//! (`{ "<song id>": seconds }`, later is positive). The lyrics themselves and their cache are never changed.

use crate::{playback::Session, theme::*, ui};
use egui::{Align2, Key, Modifiers, Rect, Ui, vec2};
use serde_json::{Value, json};

pub(super) const STEP: f64 = 0.1;
pub(super) const LIMIT: f64 = 30.;
const FIELD: &str = "lyricsShift";
/// Each arrow's square beside the words.
const ARROW: f32 = 22.;

/// A shift as it's kept: a number within ±30 s on the 0.1 s grid (so ten nudges of 0.1 make exactly 1.0).
pub(super) fn clean(seconds: f64) -> f64 {
    if !seconds.is_finite() {
        return 0.;
    }
    let r = (seconds.clamp(-LIMIT, LIMIT) * 10.).round() / 10.;
    if r == 0. { 0. } else { r }
}

/// This song's shift, 0 when it has none (or the saved value isn't a number).
pub(super) fn shift(s: &Session, id: &str) -> f64 {
    s.field(FIELD)[id].as_f64().map_or(0., clean)
}

/// Saves this song's shift. Zero takes the song out; nothing is written when nothing changes.
pub(super) fn set(s: &mut Session, id: &str, seconds: f64) {
    let seconds = clean(seconds);
    let old = s.field(FIELD).clone();
    let mut map = old.as_object().cloned().unwrap_or_default();
    if seconds == 0. {
        map.remove(id);
    } else {
        map.insert(id.into(), json!(seconds));
    }
    let new = Value::Object(map);
    if new != old && !(old.is_null() && new == json!({})) {
        s.set_field(FIELD, new);
    }
}

/// The words in the header: `TIMING` while the lyrics run as they came, else how far they've been moved.
pub(super) fn words(shift: f64) -> String {
    let shift = clean(shift);
    if shift == 0. {
        "TIMING".into()
    } else {
        let way = if shift > 0. { "LATER" } else { "EARLIER" };
        format!("{:.1} S {way}", shift.abs())
    }
}

/// The ‹ TIMING › box, laid out from the right like the header's other controls. Returns the new shift when the
/// person moved it (an arrow, `,` / `.`, or a click on the words to put it back).
pub(super) fn control(ui: &mut Ui, tint: Tint, shift: f64) -> Option<f64> {
    let text = words(shift);
    // As wide as its longest words, so the box doesn't jump as the number changes.
    let widest = ui
        .painter()
        .layout_no_wrap("00.0 S EARLIER".into(), font("HUD", 11.), pal().text)
        .size()
        .x;
    let (r, _) = ui.allocate_exact_size(vec2(widest + 20. + ARROW * 2., 26.), egui::Sense::hover());
    let earlier_rect = r.with_max_x(r.left() + ARROW);
    let later_rect = r.with_min_x(r.right() - ARROW);
    let middle = Rect::from_x_y_ranges(earlier_rect.right()..=later_rect.left(), r.y_range());
    let earlier = ui::hit(
        ui,
        earlier_rect,
        "lyrics earlier",
        "Lyrics 0.1 s earlier (,)",
    )
    .on_hover_text("Lyrics 0.1 s earlier (,)");
    let later = ui::hit(ui, later_rect, "lyrics later", "Lyrics 0.1 s later (.)")
        .on_hover_text("Lyrics 0.1 s later (.)");
    let tip = if clean(shift) == 0. {
        "Lyrics timing for this song: , earlier, . later".to_owned()
    } else {
        format!(
            "This song's lyrics run {}. Click to put them back.",
            words(shift).to_lowercase()
        )
    };
    let reset = ui::hit(ui, middle, "lyrics timing", &tip).on_hover_text(tip);

    let moved = shift != 0.;
    let p = ui.painter();
    p.rect(
        r,
        0,
        if moved {
            tint.ink(0.08)
        } else {
            egui::Color32::TRANSPARENT
        },
        (1., if moved { tint.ink(0.6) } else { pal().hair2 }),
        egui::StrokeKind::Inside,
    );
    for x in [middle.left(), middle.right()] {
        p.vline(x, r.y_range().shrink(5.), (1., pal().hair2));
    }
    for (rect, glyph, res) in [
        (earlier_rect, "back", &earlier),
        (later_rect, "fwd", &later),
    ] {
        let ink = if res.hovered() {
            pal().text
        } else {
            pal().muted
        };
        ui::glyph::draw(
            p,
            Rect::from_center_size(rect.center(), vec2(11., 11.)),
            glyph,
            ink,
        );
    }
    let ink = if moved || reset.hovered() {
        pal().text
    } else {
        pal().muted
    };
    ui::spaced(p, middle, &text, "HUD", 11., 0., ink, Align2::CENTER_CENTER);

    let mut steps = later.clicked() as i32 - earlier.clicked() as i32;
    if !ui.ctx().text_edit_focused() {
        ui.input_mut(|i| {
            steps += i.count_and_consume_key(Modifiers::NONE, Key::Period) as i32;
            steps -= i.count_and_consume_key(Modifiers::NONE, Key::Comma) as i32;
        });
    }
    if reset.clicked() && moved {
        return Some(0.);
    }
    (steps != 0)
        .then(|| clean(shift + steps as f64 * STEP))
        .filter(|&new| new != shift)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session() -> Session {
        let lib = serde_json::from_value(json!({"v":1,"tracks":[]})).unwrap();
        Session::new(Default::default(), Default::default(), lib)
    }

    #[test]
    fn shifts_stay_on_the_tenth_of_a_second_grid_within_thirty_seconds() {
        assert_eq!(clean(0.1 + 0.2), 0.3);
        let mut x = 0.;
        for _ in 0..10 {
            x = clean(x + STEP);
        }
        assert_eq!(x, 1.0);
        assert_eq!(clean(0.04), 0.);
        assert_eq!(clean(-0.04).to_bits(), 0f64.to_bits());
        assert_eq!(clean(31.), 30.);
        assert_eq!(clean(-99.), -30.);
        assert_eq!(clean(f64::NAN), 0.);
        assert_eq!(clean(f64::INFINITY), 0.);
    }

    #[test]
    fn a_song_keeps_its_own_shift_and_zero_takes_it_out() {
        let mut s = session();
        assert_eq!(shift(&s, "a"), 0.);
        set(&mut s, "a", 0.);
        assert!(
            s.field(FIELD).is_null(),
            "putting nothing back writes nothing"
        );
        set(&mut s, "a", 0.9);
        set(&mut s, "b", -0.30000000000000004);
        assert_eq!(shift(&s, "a"), 0.9);
        assert_eq!(shift(&s, "b"), -0.3);
        assert_eq!(s.field(FIELD), &json!({"a":0.9,"b":-0.3}));
        set(&mut s, "a", 0.);
        assert_eq!(s.field(FIELD), &json!({"b":-0.3}));
    }

    #[test]
    fn a_saved_shift_that_isnt_a_number_counts_as_none() {
        let mut s = session();
        s.set_field(FIELD, json!({"a":"late","b":1e9,"c":null}));
        assert_eq!(shift(&s, "a"), 0.);
        assert_eq!(shift(&s, "b"), 30.);
        assert_eq!(shift(&s, "c"), 0.);
        s.set_field(FIELD, json!("not a map"));
        assert_eq!(shift(&s, "a"), 0.);
        set(&mut s, "a", 0.5);
        assert_eq!(s.field(FIELD), &json!({"a":0.5}));
    }

    fn press(shift: f64, keys: &[Key]) -> Option<f64> {
        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        let events = keys
            .iter()
            .map(|&key| egui::Event::Key {
                key,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Modifiers::NONE,
            })
            .collect();
        let mut moved = None;
        let out = ctx.run_ui(
            egui::RawInput {
                events,
                ..Default::default()
            },
            |ui| moved = control(ui, Tint::Mono, shift),
        );
        out.drop_without_applying_deltas();
        moved
    }

    #[test]
    fn comma_and_period_move_the_lyrics_a_tenth_at_a_time() {
        assert_eq!(press(0., &[]), None);
        assert_eq!(press(0., &[Key::Period]), Some(0.1));
        assert_eq!(
            press(0.9, &[Key::Period, Key::Period]),
            Some(1.1),
            "held down: every repeat counts"
        );
        assert_eq!(press(0.1, &[Key::Comma]), Some(0.));
        assert_eq!(press(0., &[Key::Comma]), Some(-0.1));
        assert_eq!(press(0.5, &[Key::Comma, Key::Period]), None);
        assert_eq!(
            press(30., &[Key::Period]),
            None,
            "already as late as it goes"
        );
    }

    #[test]
    fn the_header_says_how_far_the_lyrics_moved() {
        assert_eq!(words(0.), "TIMING");
        assert_eq!(words(0.94), "0.9 S LATER");
        assert_eq!(words(-0.3), "0.3 S EARLIER");
        assert_eq!(words(-30.), "30.0 S EARLIER");
    }
}
