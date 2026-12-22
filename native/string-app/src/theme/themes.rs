//! Themes: String's own look and the ones built in beside it (Forest, by awepollyon), picked in Settings → Themes
//! and saved as `set.theme`. A theme is a palette every screen draws with (`pal()`), a few frame styles the shell
//! draws differently (the sidebar, its page buttons, the player bar, the search box), its own tint, and (from
//! `look`) a logo and a picture behind the pages, drawn the way a person's look.css draws its own. String's theme is
//! today's look exactly: its palette holds the colours every screen used before themes, and its frame styles are
//! `Fill::Own` and `Nav::Glow`, which draw as before.
//!
//! The theme in use is chosen once a frame from `set.theme` (`set_current`); drawing code reads it through
//! `current()` and `pal()` without a context, as egui draws on one thread.
use egui::{Color32, Context};
use std::sync::atomic::{AtomicUsize, Ordering};

/// The colours a theme's screens are drawn with: surfaces, lines and the text greys.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Palette {
    /// The page behind everything.
    pub bg: Color32,
    pub bg2: Color32,
    pub panel: Color32,
    pub panel2: Color32,
    pub raised: Color32,
    /// A dim mark: an unpicked dot, a selection.
    pub ghost: Color32,
    /// The sidebar and the player bar.
    pub deep: Color32,
    /// Hairlines, faintest first.
    pub hair: Color32,
    pub hair2: Color32,
    pub hair3: Color32,
    pub text: Color32,
    pub secondary: Color32,
    pub muted: Color32,
    /// The quietest text a person still has to read: at least 4.5:1 on String's own surfaces.
    pub faint: Color32,
    /// Behind the text: a lyric already sung, an arrow with nowhere to go, an unlit bar.
    pub dim: Color32,
}
/// How the sidebar or the player bar is filled.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Fill {
    /// String's own: `deep` with a faint light from the top.
    Own,
    /// A gradient from the top down: (place 0–1, colour).
    Stops(&'static [(f32, Color32)]),
}
/// How the sidebar's page buttons are drawn.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Nav {
    /// String's own: plain rows, the open one lit by the tint with a glowing edge.
    Glow,
    /// Boxes with a 1 px edge, the open one lighter.
    Boxed {
        fill: Color32,
        open: Color32,
        edge: Color32,
        radius: u8,
    },
}
/// Where the near-black surfaces drawn with colours of their own (menus, popups, the queue drawer) go: a grey
/// level from 0 to 32 is placed between `from` and `to`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tone {
    pub from: [u8; 3],
    pub to: [u8; 3],
}
/// A theme's logo and picture behind the pages: a look.css of its own, read the way a person's is, and the pictures
/// it names, built into String.
pub struct BuiltIn {
    pub css: &'static str,
    pub files: &'static [(&'static str, &'static [u8])],
}
pub struct Theme {
    /// Saved in `set.theme`.
    pub id: &'static str,
    pub name: &'static str,
    /// Who made it, shown on its card.
    pub by: Option<&'static str>,
    pub pal: Palette,
    /// Its own tint, used instead of Mono, Arc or Ember.
    pub tint: Option<[u8; 3]>,
    pub side: Fill,
    /// The sidebar's right edge, else `pal.hair`.
    pub side_line: Option<Color32>,
    pub nav: Nav,
    pub bar: Fill,
    /// The player bar's top line, else `pal.hair2`.
    pub bar_line: Option<Color32>,
    /// The search box's fill and edge, else String's.
    pub search: Option<(Color32, Color32)>,
    /// The 1 px edge of panels, cards, fields and popups, else each one's own hairline.
    pub edge: Option<Color32>,
    /// Where near-black surfaces with colours of their own go, else they stay.
    pub tone: Option<Tone>,
    /// Its logo and picture behind the pages, under the person's own look.css.
    pub look: Option<&'static BuiltIn>,
}

const fn rgb(r: u8, g: u8, b: u8) -> Color32 {
    Color32::from_rgb(r, g, b)
}

pub static STRING: Theme = Theme {
    id: "string",
    name: "String",
    by: None,
    pal: Palette {
        bg: rgb(5, 5, 6),
        bg2: rgb(8, 8, 10),
        panel: rgb(11, 11, 13),
        panel2: rgb(16, 16, 19),
        raised: rgb(22, 22, 26),
        ghost: rgb(58, 58, 65),
        deep: rgb(4, 4, 5),
        hair: Color32::from_rgba_premultiplied(18, 18, 18, 18),
        hair2: Color32::from_rgba_premultiplied(31, 31, 31, 31),
        hair3: Color32::from_rgba_premultiplied(56, 56, 56, 56),
        text: rgb(233, 233, 236),
        secondary: rgb(201, 201, 207),
        muted: rgb(142, 142, 150),
        faint: rgb(122, 122, 131),
        dim: rgb(90, 90, 98),
    },
    tint: None,
    side: Fill::Own,
    side_line: None,
    nav: Nav::Glow,
    bar: Fill::Own,
    bar_line: None,
    search: None,
    edge: None,
    tone: None,
    look: None,
};

/// A light blue line at `alpha` (0–255), for Forest's hairlines.
const fn mist(alpha: u8) -> Color32 {
    // premultiplied by hand: from_rgba_unmultiplied isn't const
    let k = alpha as u32;
    Color32::from_rgba_premultiplied(
        (95 * k / 255) as u8,
        (151 * k / 255) as u8,
        (186 * k / 255) as u8,
        alpha,
    )
}

/// Forest, by awepollyon: a foggy forest lake behind the pages, a teal-to-navy sidebar with boxed page buttons, navy
/// panels and player bar, and a light blue tint. The colours were measured from awepollyon's own screenshot and
/// mockup.
pub static FOREST: Theme = Theme {
    id: "forest",
    name: "Forest",
    by: Some("awepollyon"),
    pal: Palette {
        bg: rgb(10, 33, 48),
        bg2: rgb(11, 35, 51),
        panel: rgb(12, 34, 49),
        panel2: rgb(16, 41, 59),
        raised: rgb(22, 52, 74),
        ghost: rgb(44, 84, 112),
        deep: rgb(11, 31, 45),
        hair: mist(26),
        hair2: mist(46),
        hair3: mist(90),
        text: rgb(233, 233, 236),
        secondary: rgb(201, 201, 207),
        muted: rgb(160, 160, 168),
        faint: rgb(130, 130, 138),
        dim: rgb(130, 130, 138),
    },
    tint: Some([91, 170, 231]),
    side: Fill::Stops(&[
        (0., rgb(38, 101, 137)),
        (0.6, rgb(19, 56, 78)),
        (1., rgb(10, 33, 48)),
    ]),
    side_line: Some(rgb(68, 120, 151)),
    nav: Nav::Boxed {
        fill: rgb(12, 37, 54),
        open: rgb(22, 61, 87),
        edge: rgb(95, 151, 186),
        radius: 2,
    },
    bar: Fill::Stops(&[(0., rgb(21, 39, 53)), (1., rgb(11, 31, 45))]),
    bar_line: Some(rgb(76, 119, 148)),
    search: Some((rgb(12, 44, 58), rgb(0, 50, 83))),
    edge: Some(rgb(37, 91, 139)),
    tone: Some(Tone {
        from: [6, 22, 33],
        to: [26, 60, 84],
    }),
    look: Some(&FOREST_LOOK),
};
/// Forest's logo and photo: the look.css awepollyon wrote for String 1.x, its tint left to the theme.
static FOREST_LOOK: BuiltIn = BuiltIn {
    css: concat!(
        ".brand > * { display: none; }\n",
        ".brand { height: 100px; padding: 5px 8px; ",
        "background: url(forest-logo.png) center center / contain no-repeat content-box; }\n",
        "#main { background: url(forest-background.webp) center / cover no-repeat; }\n",
    ),
    files: &[
        (
            "forest-logo.png",
            include_bytes!("../../assets/themes/forest/forest-logo.png"),
        ),
        (
            "forest-background.webp",
            include_bytes!("../../assets/themes/forest/forest-background.webp"),
        ),
    ],
};

/// Every theme, in the order Settings shows them: String first.
pub static ALL: [&Theme; 2] = [&STRING, &FOREST];

/// The theme saved as `id`: String when there's none or it's one String doesn't have.
pub fn by_id(id: Option<&str>) -> &'static Theme {
    ALL.iter()
        .find(|t| Some(t.id) == id)
        .copied()
        .unwrap_or(&STRING)
}

static CURRENT: AtomicUsize = AtomicUsize::new(0);

/// The theme drawn with this frame.
pub fn current() -> &'static Theme {
    ALL.get(CURRENT.load(Ordering::Relaxed))
        .copied()
        .unwrap_or(&STRING)
}
/// The current theme's palette.
pub fn pal() -> &'static Palette {
    &current().pal
}
/// Once a frame, before anything draws: the theme to draw with. A change restyles egui's own widgets too.
pub fn set_current(ctx: &Context, t: &'static Theme) {
    let i = ALL.iter().position(|x| x.id == t.id).unwrap_or(0);
    if CURRENT.swap(i, Ordering::Relaxed) != i {
        super::apply_visuals(ctx, &t.pal);
        ctx.request_repaint();
    }
}
/// A near-black surface drawn with a colour of its own, in the current theme.
pub fn tone(c: Color32) -> Color32 {
    tone_in(current(), c)
}
/// A near-black grey (every channel at most 32 and within 4 of the others) placed on `t`'s tone by its brightest
/// channel, its alpha kept; anything else, or any colour in a theme without a tone, stays as it is.
pub fn tone_in(t: &Theme, c: Color32) -> Color32 {
    let Some(tone) = t.tone else {
        return c;
    };
    let [r, g, b, a] = c.to_srgba_unmultiplied();
    let (hi, lo) = (r.max(g).max(b), r.min(g).min(b));
    if hi > 32 || hi - lo > 4 {
        return c;
    }
    let k = hi as f32 / 32.;
    let [r, g, b] = [0, 1, 2].map(|i| {
        (tone.from[i] as f32 + (tone.to[i] as f32 - tone.from[i] as f32) * k).round() as u8
    });
    Color32::from_rgba_unmultiplied(r, g, b, a)
}
/// The edge of a panel, card, field or popup: the theme's, else `own` (the hairline it has in String).
pub fn edge_or(own: Color32) -> Color32 {
    current().edge.unwrap_or(own)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::Tint;

    #[test]
    fn string_palette_is_todays() {
        let p = STRING.pal;
        assert_eq!(p.bg, Color32::from_rgb(5, 5, 6));
        assert_eq!(p.bg2, Color32::from_rgb(8, 8, 10));
        assert_eq!(p.panel, Color32::from_rgb(11, 11, 13));
        assert_eq!(p.panel2, Color32::from_rgb(16, 16, 19));
        assert_eq!(p.raised, Color32::from_rgb(22, 22, 26));
        assert_eq!(p.ghost, Color32::from_rgb(58, 58, 65));
        assert_eq!(p.deep, Color32::from_rgb(4, 4, 5));
        assert_eq!(p.hair, Color32::from_rgba_premultiplied(18, 18, 18, 18));
        assert_eq!(p.hair2, Color32::from_rgba_premultiplied(31, 31, 31, 31));
        assert_eq!(p.hair3, Color32::from_rgba_premultiplied(56, 56, 56, 56));
        assert_eq!(p.text, Color32::from_rgb(233, 233, 236));
        assert_eq!(p.secondary, Color32::from_rgb(201, 201, 207));
        assert_eq!(p.muted, Color32::from_rgb(142, 142, 150));
        assert_eq!(p.faint, Color32::from_rgb(122, 122, 131));
        assert_eq!(p.dim, Color32::from_rgb(90, 90, 98));
    }

    #[test]
    fn unknown_or_missing_theme_is_string() {
        assert_eq!(by_id(None).id, "string");
        assert_eq!(by_id(Some("nope")).id, "string");
        assert_eq!(by_id(Some("")).id, "string");
        assert_eq!(by_id(Some("forest")).id, "forest");
        assert_eq!(ALL.map(|t| t.id), ["string", "forest"]);
    }

    #[test]
    fn forest_brings_its_tint() {
        assert_eq!(
            Tint::parse(Some("arc"), &FOREST),
            Tint::Theme([91, 170, 231])
        );
        assert_eq!(Tint::parse(Some("arc"), &STRING), Tint::Arc);
        assert_eq!(Tint::parse(None, &STRING), Tint::Mono);
        assert_eq!(Tint::Theme([91, 170, 231]).rgb(), [91, 170, 231]);
    }

    #[test]
    fn tone_maps_near_black_to_navy() {
        assert_eq!(
            tone_in(&FOREST, Color32::from_rgb(8, 8, 10)),
            Color32::from_rgb(12, 34, 49)
        );
        let glass = tone_in(&FOREST, Color32::from_rgba_unmultiplied(7, 7, 9, 209));
        assert_eq!(glass.to_srgba_unmultiplied()[3], 209);
        assert_ne!(glass, Color32::from_rgba_unmultiplied(7, 7, 9, 209));
        let red = Color32::from_rgb(200, 40, 40);
        assert_eq!(tone_in(&FOREST, red), red);
        for c in [
            Color32::from_rgb(8, 8, 10),
            Color32::from_rgba_unmultiplied(7, 7, 9, 209),
            Color32::from_rgba_premultiplied(4, 4, 5, 170),
            red,
        ] {
            assert_eq!(tone_in(&STRING, c), c);
        }
    }

    /// WCAG 2 contrast between two opaque colours.
    fn contrast(a: Color32, b: Color32) -> f32 {
        let lum = |c: Color32| {
            let lin = |v: u8| {
                let v = v as f32 / 255.;
                if v <= 0.04045 {
                    v / 12.92
                } else {
                    ((v + 0.055) / 1.055).powf(2.4)
                }
            };
            0.2126 * lin(c.r()) + 0.7152 * lin(c.g()) + 0.0722 * lin(c.b())
        };
        let (x, y) = (lum(a), lum(b));
        (x.max(y) + 0.05) / (x.min(y) + 0.05)
    }

    #[test]
    fn string_small_text_stays_readable() {
        let p = STRING.pal;
        for under in [p.bg, p.deep, p.bg2, p.panel] {
            let (faint, muted) = (contrast(p.faint, under), contrast(p.muted, under));
            assert!(faint >= 4.5, "faint on {under:?} is {faint}");
            assert!(muted > faint + 1., "muted still stands above faint on {under:?}");
        }
    }

    #[test]
    fn a_rows_date_stays_readable_when_the_row_is_chosen() {
        use crate::theme::Tint;
        for (theme, tint) in [
            (&STRING, Tint::Mono),
            (&STRING, Tint::Arc),
            (&STRING, Tint::Ember),
            (&FOREST, Tint::Theme(FOREST.tint.unwrap())),
        ] {
            let ink = crate::ui::row_dates::ink(&theme.pal);
            // A chosen row in Songs, the lightest a row gets.
            let chosen = theme.pal.bg.blend(tint.ink(0.105));
            for under in [theme.pal.bg, chosen] {
                let seen = contrast(ink, under);
                assert!(seen >= 4.5, "{} {tint:?}: a date on {under:?} is {seen}", theme.id);
            }
        }
    }

    #[test]
    fn forest_text_stays_readable() {
        let p = FOREST.pal;
        for under in [p.deep, p.panel, Color32::from_rgb(19, 56, 78)] {
            assert!(contrast(p.muted, under) >= 4.5, "muted on {under:?}");
            assert!(contrast(p.faint, under) >= 3.0, "faint on {under:?}");
            assert!(contrast(p.text, under) >= 7.0, "text on {under:?}");
        }
    }
}
