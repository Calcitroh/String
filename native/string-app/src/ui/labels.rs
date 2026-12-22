//! Reuse unchanged one-line layouts at the same point in consecutive
//! passes. This avoids rebuilding the owned text and style vectors just
//! to ask egui for the same galley. The painter still places and clips
//! each label independently, including during movement and fades.
use egui::{Align2, Color32, Context, FontId, Galley, Painter, Pos2};
use std::{cell::RefCell, sync::Arc};

struct Line {
    // None measures the untruncated line, including link hit boxes.
    width: Option<f32>,
    galley: Arc<Galley>,
}
impl Line {
    fn matches(
        &self,
        text: &str,
        width: Option<f32>,
        font: &FontId,
        spacing: f32,
        color: Color32,
    ) -> bool {
        let job = &self.galley.job;
        // Store the original width too. egui rounds its own wrapping limit.
        let [section] = job.sections.as_slice() else {
            return false;
        };
        let style = &section.format;
        self.width == width
            && style.extra_letter_spacing == spacing
            && style.color == color
            && style.font_id == *font
            && job.text == text
    }
}

#[derive(Default)]
struct Lines {
    active: Option<Context>,
    first: Option<Arc<Galley>>,
    slots: Vec<Line>,
    used: usize,
    nested: usize,
}
thread_local! {
    static LINES:RefCell<Lines>=RefCell::default();
}

#[must_use]
pub struct Pass(bool);

pub fn begin(ctx: &Context) -> Pass {
    Pass(LINES.with_borrow_mut(|saved| {
        // Nested views can bypass this optimization. Do not replace an
        // outer view's state partway through its pass.
        if saved.active.is_some() {
            saved.nested += 1;
            return false;
        }
        saved.active = Some(ctx.clone());
        saved.used = 0;
        true
    }))
}

impl Drop for Pass {
    fn drop(&mut self) {
        LINES.with_borrow_mut(|saved| {
            if self.0 {
                saved.active = None;
                saved.slots.truncate(saved.used.saturating_sub(1));
                if saved.used == 0 {
                    saved.first = None;
                }
            } else {
                saved.nested -= 1;
            }
        });
    }
}

/// One normal egui lookup, on the first actual label, validates the font
/// atlas for this pass. A reset on scale, font, glyph atlas or viewport
/// change drops egui's cached reference, so identity cannot match across
/// that boundary. Holding the previous reference prevents address reuse.
pub(super) fn layout(
    p: &Painter,
    text: &str,
    width: f32,
    font: FontId,
    spacing: f32,
    color: Color32,
) -> Arc<Galley> {
    line(p, text, Some(width), font, spacing, color)
}

pub(crate) fn unwrapped(p: &Painter, text: &str, font: FontId, color: Color32) -> Arc<Galley> {
    line(p, text, None, font, 0., color)
}

/// The whole line, with `spacing` px between its letters.
pub(crate) fn unwrapped_spaced(p: &Painter, text: &str, font: FontId, spacing: f32, color: Color32) -> Arc<Galley> {
    line(p, text, None, font, spacing, color)
}

/// Same positioning as Painter::text, with the one-line layout above.
pub(crate) fn anchored(
    p: &Painter,
    pos: Pos2,
    anchor: Align2,
    text: &str,
    font: FontId,
    color: Color32,
) {
    let galley = unwrapped(p, text, font, color);
    let rect = anchor.anchor_size(pos, galley.size());
    p.galley(rect.min, galley, color);
}

/// One temporary buffer for all the visible row numbers and times in a table.
#[derive(Default)]
pub(crate) struct RowText(String);
impl RowText {
    pub fn number(&mut self, n: usize) -> &str {
        use std::fmt::Write;
        self.0.clear();
        write!(&mut self.0, "{n}").unwrap();
        &self.0
    }
    pub fn duration(&mut self, seconds: f64) -> &str {
        self.0.clear();
        crate::theme::append_time(&mut self.0, seconds);
        &self.0
    }
}

fn line(
    p: &Painter,
    text: &str,
    width: Option<f32>,
    font: FontId,
    spacing: f32,
    color: Color32,
) -> Arc<Galley> {
    let make = |font| {
        let mut job = egui::text::LayoutJob::single_section(
            text.into(),
            egui::TextFormat {
                font_id: font,
                extra_letter_spacing: spacing,
                color,
                ..Default::default()
            },
        );
        if let Some(width) = width {
            job.wrap = egui::text::TextWrapping {
                max_width: width,
                max_rows: 1,
                break_anywhere: true,
                overflow_character: Some('…'),
            };
        }
        p.layout_job(job)
    };
    LINES.with(|lines| {
        let Ok(mut saved) = lines.try_borrow_mut() else {
            return make(font);
        };
        if saved.nested > 0 || saved.active.as_ref() != Some(p.ctx()) || saved.used >= 512 {
            return make(font);
        }
        let index = saved.used;
        saved.used += 1;
        if index == 0 {
            let current = make(font);
            if !saved
                .first
                .as_ref()
                .is_some_and(|old| Arc::ptr_eq(old, &current))
            {
                saved.slots.clear();
            }
            saved.first = Some(Arc::clone(&current));
            return current;
        }
        let index = index - 1;
        if let Some(line) = saved.slots.get(index)
            && line.matches(text, width, &font, spacing, color)
        {
            return Arc::clone(&line.galley);
        }
        let galley = make(font);
        let entry = Line {
            width,
            galley: Arc::clone(&galley),
        };
        if let Some(slot) = saved.slots.get_mut(index) {
            *slot = entry;
        } else {
            saved.slots.push(entry);
        }
        galley
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn row_text_reuses_storage_across_shorter_numbers_and_times() {
        let mut row = RowText::default();
        for n in [usize::MAX, 1, 53, 0, 28_903] {
            assert_eq!(row.number(n), n.to_string());
            for t in [f64::INFINITY, 0., -1., 59.999, 60., 3601., f64::NAN, 3.2] {
                assert_eq!(row.duration(t), crate::theme::time(t));
            }
        }
    }
    fn frame(
        ctx: &Context,
        heading: &str,
        text: &str,
        width: f32,
        size: f32,
        spacing: f32,
        color: Color32,
    ) -> Arc<Galley> {
        let mut line = None;
        let output = ctx.run_ui(Default::default(), |ui| {
            let _pass = begin(ctx);
            let p = ui.painter();
            layout(
                p,
                heading,
                147.,
                FontId::proportional(15.),
                0.,
                Color32::WHITE,
            );
            line = Some(layout(
                p,
                text,
                width,
                FontId::proportional(size),
                spacing,
                color,
            ));
        });
        output.drop_without_applying_deltas();
        line.unwrap()
    }
    #[test]
    fn reusable_lines_expire_on_content_style_and_scale_changes() {
        let ctx = Context::default();
        let fixed = || frame(&ctx, "Tracks", "Album / 漢字", 62., 14., 0., Color32::WHITE);
        let first = fixed();
        for _ in 0..5 {
            assert!(Arc::ptr_eq(&first, &fixed()));
        }
        for (text, width, size, spacing, color) in [
            ("New", 62., 14., 0., Color32::WHITE),
            ("Album / 漢字", 93., 14., 0., Color32::WHITE),
            ("Album / 漢字", 62., 15., 0., Color32::WHITE),
            ("Album / 漢字", 62., 14., 0.5, Color32::WHITE),
            ("Album / 漢字", 62., 14., 0., Color32::RED),
        ] {
            let a = fixed();
            let b = frame(&ctx, "Tracks", text, width, size, spacing, color);
            assert!(!Arc::ptr_eq(&a, &b));
            assert_eq!(b.job.text, text);
            assert_eq!(b.job.sections[0].format.color, color);
            assert_eq!(b.job.sections[0].format.extra_letter_spacing, spacing);
            assert_eq!(b.job.sections[0].format.font_id.size, size);
        }
        let a = fixed();
        ctx.set_pixels_per_point(2.);
        let b = fixed();
        assert!(!Arc::ptr_eq(&a, &b));
        assert_eq!(b.pixels_per_point, 2.);
        // A second window with the same text and scale still has its own fonts.
        let other = Context::default();
        other.set_pixels_per_point(2.);
        let c = frame(
            &other,
            "Tracks",
            "Album / 漢字",
            62.,
            14.,
            0.,
            Color32::WHITE,
        );
        assert!(!Arc::ptr_eq(&b, &c));
    }

    #[test]
    fn natural_link_widths_match_egui_when_resizing_and_switching_to_ellipsis() {
        let ctx = Context::default();
        let measure = |text: &str, size: f32, ellipsize: bool| {
            let mut measured = None;
            let output = ctx.run_ui(Default::default(), |ui| {
                let _pass = begin(&ctx);
                let p = ui.painter();
                let font = FontId::proportional(size);
                let ink = Color32::LIGHT_GRAY;
                layout(p, "Playlist", 150., FontId::proportional(18.), 0., ink);
                measured = Some(if ellipsize {
                    layout(p, text, 35., font, 0., ink)
                } else {
                    let cached = unwrapped(p, text, font.clone(), ink);
                    let actual = p.layout_no_wrap(text.to_owned(), font, ink);
                    assert_eq!(actual.size(), cached.size());
                    assert_eq!(actual.rows.len(), cached.rows.len());
                    cached
                });
            });
            output.drop_without_applying_deltas();
            measured.unwrap()
        };
        let text = "Été / Music for a Long Road 東京";
        let full = measure(text, 14., false);
        assert!(Arc::ptr_eq(&full, &measure(text, 14., false)));
        assert!(measure(text, 14., true).size().x < full.size().x);
        assert_eq!(measure(text, 14., false).size(), full.size());
        assert_ne!(measure(text, 18., false).size(), full.size());
        measure("Two\nlines", 14., false);
        ctx.set_pixels_per_point(1.5);
        assert_eq!(measure(text, 14., false).pixels_per_point, 1.5);
    }

    #[test]
    fn whole_spaced_lines_are_reused_until_their_spacing_changes() {
        let ctx = Context::default();
        let title = |spacing: f32| {
            let (mut line, mut slots) = (None, 0);
            let output = ctx.run_ui(Default::default(), |ui| {
                let _pass = begin(&ctx);
                let (p, ink) = (ui.painter(), Color32::WHITE);
                layout(p, "Playlist", 150., FontId::proportional(18.), 0., ink);
                line = Some(unwrapped_spaced(p, "Night drive", FontId::proportional(48.), spacing, ink));
                slots = LINES.with_borrow(|s| s.used);
            });
            output.drop_without_applying_deltas();
            (line.unwrap(), slots)
        };
        let (close, slots) = title(-0.96);
        assert_eq!(slots, 2, "the title takes a slot of its own");
        assert!(Arc::ptr_eq(&close, &title(-0.96).0));
        let plain = title(0.).0;
        assert!(close.size().x < plain.size().x, "{} against {}", close.size().x, plain.size().x);
        assert_eq!(close.rows.len(), 1);
    }

    #[test]
    fn short_and_nested_frames_release_old_rows() {
        let ctx = Context::default();
        let first = frame(&ctx, "Top", "Body", 200., 16., 1., Color32::BLUE);
        assert_eq!(LINES.with_borrow(|s| s.slots.len()), 1);
        let output = ctx.run_ui(Default::default(), |ui| {
            let _outer = begin(&ctx);
            let p = ui.painter();
            layout(
                p,
                "Top",
                147.,
                FontId::proportional(15.),
                0.,
                Color32::WHITE,
            );
            {
                let _inner = begin(&ctx);
                layout(
                    p,
                    "Other",
                    40.,
                    FontId::proportional(9.),
                    0.,
                    Color32::WHITE,
                );
            }
            assert_eq!(LINES.with_borrow(|s| s.used), 1);
        });
        output.drop_without_applying_deltas();
        assert_eq!(LINES.with_borrow(|s| s.slots.len()), 0);
        let newer = frame(&ctx, "Top", "Body", 200., 16., 1., Color32::BLUE);
        assert_eq!(newer.job, first.job);
        assert!(!Arc::ptr_eq(&first, &newer));
    }
}
