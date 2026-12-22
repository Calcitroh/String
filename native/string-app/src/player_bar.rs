use crate::{
    model::Song,
    route::Route,
    theme::{themes, *},
    ui::{self, area, covers::Size},
    view::{Overlay, View},
};
use egui::{
    Align2, Color32, Galley, Painter, Pos2, Rangef, Rect, Ui, Vec2, pos2, text::CCursor, vec2,
};
use std::sync::Arc;
use string_core::queue::Repeat;

struct BarLayout {
    song_width: f32,
    controls_width: f32,
    expand: Rect,
    rail: Rect,
    mute_x: f32,
    queue_x: f32,
    lyrics_x: f32,
    bars_x: Option<f32>,
}

impl BarLayout {
    fn new(r: Rect) -> Self {
        let fr = (r.width() - 72.) / 3.6;
        let song_width = fr.max(200.);
        let controls_width = (fr * 1.6).max(320.);
        let right_column = r.left() + 3. * 18. + song_width + controls_width;
        let cy = r.center().y;
        let expand = area(r.right() - 18. - 32., cy - 16., 32., 32.);
        let vol_width = if r.width() > 1100. { 110. } else { 56. };
        let rail = area(expand.left() - 6. - vol_width, cy - 11., vol_width, 22.);
        let mute_x = rail.left() - 6. - 32.;
        let queue_x = mute_x - 38.;
        let lyrics_x = queue_x - 38.;
        let mini = lyrics_x - 12. - 92.;
        Self {
            song_width,
            controls_width,
            expand,
            rail,
            mute_x,
            queue_x,
            lyrics_x,
            bars_x: (mini > right_column).then_some(mini),
        }
    }
}

pub(crate) fn bars_fit(r: Rect) -> bool {
    BarLayout::new(r).bars_x.is_some()
}

/// "artist · album" under the title, one line cut with "…" at the end of its room. Each name opens its own page; the
/// rest of the corner (the cover, the title, the space around them) goes to the song.
struct Names {
    at: Rect,
    line: Arc<Galley>,
    artist: Rangef,
    album: Rangef,
}

impl Names {
    fn new(p: &Painter, r: Rect, song: Option<&Song>) -> Option<Self> {
        let song = song?;
        let artist = song.artist_name();
        let text = if song.album.is_empty() {
            artist.to_owned()
        } else {
            format!("{artist} · {}", song.album)
        };
        let color = Color32::PLACEHOLDER;
        let (at, line) = ui::place(p, r, &text, "UI", 12., 0., color, Align2::LEFT_CENTER)?;
        // a letter cut away counts as the line's end
        let x = |n| at.left() + line.pos_from_cursor(CCursor::new(n)).left();
        let end = artist.chars().count();
        Some(Self {
            artist: Rangef::new(at.left(), x(end)),
            album: Rangef::new(x(end + 3), at.right()),
            at,
            line,
        })
    }
    /// Draws the line, the name under the pointer lit and underlined. Returns the page a click asked for, and where the
    /// song's menu should open: a right-click on a name counts as one on the song.
    fn show(
        self,
        ui: &mut Ui,
        r: Rect,
        song: &Song,
        key: Option<u64>,
        mut menu: Option<Pos2>,
        t: Tint,
    ) -> (Option<Route>, Option<Pos2>) {
        let mut page = None;
        let mut lit = None;
        for (id, x, name, to, route) in [
            (
                "bar artist",
                self.artist,
                &song.artist,
                &song.artist_key,
                Route::Artist as fn(Arc<str>) -> Route,
            ),
            (
                "bar album",
                self.album,
                &song.album,
                &song.album_key,
                Route::Album,
            ),
        ] {
            if to.is_empty() || x.span() <= 0. {
                continue;
            }
            // the key: a click that ends on the next song isn't one on its artist
            let link = ui::hit(ui, Rect::from_x_y_ranges(x, r.y_range()), (id, key), name)
                .on_hover_cursor(egui::CursorIcon::PointingHand);
            menu = menu.or(ui::menus::menu_pos(&link));
            if link.clicked() {
                page = Some(route(to.clone()));
            }
            if link.hovered() || link.has_focus() {
                lit = Some(x);
            }
        }
        let p = ui.painter();
        let Some(x) = lit else {
            ui::paint_placed(p, r, 0., self.at, self.line, pal().muted);
            return (page, menu);
        };
        for (part, color) in [
            (Rangef::new(r.left(), x.min), pal().muted),
            (x, pal().text),
            (Rangef::new(x.max, r.right()), pal().muted),
        ] {
            if part.span() > 0. {
                let clip = Rect::from_x_y_ranges(part, r.y_range().expand(3.));
                p.with_clip_rect(p.clip_rect().intersect(clip)).galley(
                    self.at.min,
                    self.line.clone(),
                    color,
                );
            }
        }
        if let Some(row) = self.line.rows.first()
            && let Some(glyph) = row.glyphs.first()
        {
            let baseline = self.at.top() + row.pos.y + glyph.pos.y;
            p.hline(x, baseline + 3., (1., t.ink(0.5)));
        }
        (page, menu)
    }
}

/// The player bar, laid out as the web version's grid: three columns (`minmax(200px, 1fr) minmax(320px, 1.6fr)
/// minmax(200px, 1fr)`, 18 px gaps and padding): the song on the left, the controls and seek bar in the middle, the
/// rest on the right.
pub fn show(ui: &mut Ui, v: &mut View<'_>) {
    let r = ui.max_rect();
    let p = ui.painter().clone();
    let t = v.tint;
    let theme = themes::current();
    match theme.bar {
        themes::Fill::Own => {
            p.rect_filled(r, 0, pal().deep);
            ui::gradient(
                &p,
                r.with_max_y(r.top() + r.height() * 0.6),
                white(0.035),
                Color32::TRANSPARENT,
                false,
            );
        }
        themes::Fill::Stops(stops) => ui::stops(&p, r, stops),
    }
    p.hline(
        r.x_range(),
        r.top(),
        (1., theme.bar_line.unwrap_or(pal().hair2)),
    );
    let layout = BarLayout::new(r);
    let (c1, c2) = (layout.song_width, layout.controls_width);
    let x0 = r.left() + 18.;
    let x1 = x0 + c1 + 18.;
    let mid = x1 + c2 / 2.;
    let cy = r.center().y;
    let y = r.top() + 30.;
    let song = v.s.bar_song(v.st);
    let duration = song.map_or(0., |s| v.st.duration.unwrap_or(s.duration));
    let position = if song.is_some() { v.st.position } else { 0. };
    let cy2 = r.top() + 65.;
    let seek_w = c2.min(620.);
    let seek = area(mid - seek_w / 2. + 58., cy2 - 9., seek_w - 116., 18.);
    // A release belongs to the widget pressed, including the queue occurrence it showed.
    let seek_scope = ui.scope_id().with(song.and(v.st.key));
    let mut seek_ui = ui.new_child(egui::UiBuilder::new().scope_id(seek_scope).max_rect(seek));
    let (response, val) = ui::rail(
        &mut seek_ui,
        seek,
        "Seek",
        (position / duration.max(0.01)) as f32,
        t,
    );
    let preview = val.map_or(position, |n| f64::from(n) * duration);
    // the lit line along the top edge, brightest where the song has got to
    if duration > 0. {
        let at = r.left() + r.width() * (preview / duration).clamp(0., 1.) as f32;
        let line = Rect::from_min_max(pos2(r.left(), r.top()), pos2(at, r.top() + 1.));
        ui::gradient(&p, line, Color32::TRANSPARENT, t.ink(0.35), true);
        let tail = Rect::from_min_max(
            pos2(at, r.top()),
            pos2((at + r.width() * 0.12).min(r.right()), r.top() + 1.),
        );
        ui::gradient(&p, tail, t.ink(0.35), Color32::TRANSPARENT, true);
    }
    // left: the cover, the title over "artist · album", and the like button just after the longer of the two
    let sr = area(x0, cy - 28., 56., 56.);
    ui::sleeve(
        &p,
        sr,
        song.and_then(|s| v.covers.get(&s.cover, Size::Small, v.mono.then_some(t))),
    );
    let text_x = sr.right() + 13.;
    let text_w = (c1 - 56. - 13. - 13. - 32.).max(40.);
    let title = ui::spaced(
        &p,
        area(text_x, cy - 18., text_w, 18.),
        song.map_or("Nothing playing", |s| &s.title),
        "Medium",
        13.5,
        0.,
        pal().text,
        Align2::LEFT_CENTER,
    );
    let sub_r = area(text_x, cy + 2., text_w, 16.);
    let names = Names::new(&p, sub_r, song);
    let text_end = title
        .right()
        .max(names.as_ref().map_or(text_x, |n| n.at.right()));
    let liked = song.is_some_and(|s| !v.s.field("liked")[s.id.as_str()].is_null());
    let has_song = song.is_some();
    let info = ui::hit(
        ui,
        area(sr.left(), sr.top(), text_end - sr.left(), 56.),
        "jump song",
        "Show current song",
    );
    let mut menu = ui::menus::menu_pos(&info);
    let mut page = None;
    if let (Some(names), Some(s)) = (names, song) {
        (page, menu) = names.show(ui, sub_r, s, v.st.key, menu, t);
    }
    if let (Some(at), Some(s)) = (menu, song) {
        ui::menus::track_menu(vec![s.id.clone()], at, ui::menus::Origin::none());
    }
    if let Some(page) = page {
        v.go(page);
    } else if info.clicked() {
        v.jump_current();
    }
    if has_song
        && ui::like_btn(
            ui,
            area(text_end + 13., cy - 16., 32., 32.),
            "Like current song",
            liked,
            t,
        )
        .clicked()
    {
        v.like_current();
    }
    // middle: shuffle, previous, play, next, repeat (10 px apart), the seek bar under them
    for (dx, icon, name, on) in [
        (-88., "shuffle", "Shuffle", v.s.state.queue.shuffled()),
        (-46., "prev", "Previous", false),
        (46., "next", "Next", false),
        (
            88.,
            "repeat",
            "Repeat",
            v.s.state.queue.repeat() != Repeat::Off,
        ),
    ] {
        let b = Rect::from_center_size(pos2(mid + dx, y), vec2(32., 32.));
        let mode = matches!(icon, "shuffle" | "repeat");
        if ui::round_btn(ui, b, icon, name, on, mode, t).clicked() {
            match icon {
                "shuffle" => v.shuffle(),
                "prev" => v.s.previous(v.player),
                "next" => v.s.next(v.player),
                _ => v.repeat(),
            }
        }
        if icon == "repeat" && v.s.state.queue.repeat() == Repeat::One {
            ui::label(
                &p,
                area(b.right() - 9., b.top() + 1., 8., 10.),
                "1",
                "Mono",
                8.5,
                t.ink(1.),
            );
        }
    }
    if ui::play_big(
        ui,
        Rect::from_center_size(pos2(mid, y), Vec2::splat(40.)),
        has_song && v.st.playing,
        t,
    )
    .clicked()
    {
        v.s.toggle(v.player);
    }
    if let Some(key) = v.s.bar_song(v.st).and(v.st.key)
        && duration > 0.
    {
        if response.clicked_by(egui::PointerButton::Primary)
            || response.drag_stopped_by(egui::PointerButton::Primary)
        {
            v.s.seek_from_bar(v.player, key, preview);
        }
        loop_controls(ui, v, &response, duration);
    }
    ui::spaced(
        &p,
        area(seek.left() - 58., cy2 - 9., 48., 18.),
        &time(preview),
        "Mono",
        11.,
        0.,
        pal().muted,
        Align2::CENTER_CENTER,
    );
    let remain = v.s.setting("timeLeft") == true;
    let end = if remain {
        format!("-{}", time(duration - preview))
    } else {
        time(duration)
    };
    let total = area(seek.right() + 10., cy2 - 9., 48., 18.);
    ui::spaced(
        &p,
        total,
        &end,
        "Mono",
        11.,
        0.,
        pal().muted,
        Align2::CENTER_CENTER,
    );
    if ui::hit(ui, total, "duration", "Toggle time remaining").clicked() {
        v.s.set_setting("timeLeft", (!remain).into());
    }
    // right, from the edge in: Now Playing, the volume, mute, the queue, lyrics and the small visualizer (6 px apart)
    if let Some(mini) = layout.bars_x
        && v.s.setting("viz").as_bool().unwrap_or(true)
    {
        for i in 0..18 {
            let band = ((i as f32 / 18.).powf(1.25) * 64. * 0.82) as usize;
            let level = v.viz.level[band];
            let h = (level * 28.).max(2.);
            p.rect_filled(
                area(mini + 8. + i as f32 * 4.1, cy + 13. - h, 2.2, h),
                0,
                t.ink((0.24 + level * 0.7) * 0.9),
            );
        }
    }
    if ui::round_btn(
        ui,
        area(layout.lyrics_x, cy - 16., 32., 32.),
        "mic",
        "Lyrics",
        v.views.overlay == Some(Overlay::Lyrics),
        false,
        t,
    )
    .clicked()
    {
        v.record(Overlay::Lyrics);
    }
    ui::queue_drawer::button(ui, v, area(layout.queue_x, cy - 16., 32., 32.));
    let mute = ui::round_btn(
        ui,
        area(layout.mute_x, cy - 16., 32., 32.),
        if v.s.muted() { "mute" } else { "vol" },
        "Mute",
        v.s.muted(),
        false,
        t,
    );
    if mute.clicked() {
        v.mute();
    }
    let (vol, n) = ui::rail(ui, layout.rail, "Volume", v.s.audible_volume(), t);
    if let Some(n) = n {
        // Directly moving the volume slider also releases mute at its zero endpoint.
        if n == 0. && v.s.muted() {
            v.s.set_field("muted", false.into());
        }
        v.volume(n);
    }
    if vol.hovered() || mute.hovered() {
        let wheel = ui.input(|i| {
            i.events
                .iter()
                .filter_map(|e| match e {
                    egui::Event::MouseWheel { delta, .. } => Some(delta.y),
                    _ => None,
                })
                .sum::<f32>()
        });
        if wheel != 0. {
            v.volume(v.s.audible_volume() + 0.05 * wheel.signum());
        }
    }
    if ui::round_btn(
        ui,
        layout.expand,
        "expand",
        "Now Playing",
        v.views.overlay.is_some(),
        false,
        t,
    )
    .clicked()
    {
        v.record(Overlay::Record);
    }
}

fn loop_controls(ui: &mut Ui, v: &mut View<'_>, response: &egui::Response, duration: f64) {
    let seek = response.rect;
    let mid = seek.center().x;
    let cy2 = seek.center().y;
    let loop_range = v.s.current().and_then(|s| v.s.loop_for(&s.id));
    let p = ui.painter().clone();
    let t = v.tint;
    let anchor = response.id.with("loop point");
    if response.secondary_clicked()
        && let Some(pt) = response.interact_pointer_pos()
    {
        let at = f64::from(((pt.x - seek.left()) / seek.width()).clamp(0., 1.)) * duration;
        ui.data_mut(|d| d.insert_temp(anchor, (v.st.key, at)));
    }
    response.context_menu(|menu| {
        let Some((key, at)) = menu.data(|d| d.get_temp::<(Option<u64>, f64)>(anchor)) else {
            return;
        };
        if key != v.st.key {
            menu.close();
            return;
        }
        menu.label(format!("Loop · at {}", time(at)));
        for (label, start) in [("Start the loop here", true), ("End the loop here", false)] {
            if menu.button(label).clicked() {
                v.s.set_loop(v.player, Some((start, at)));
                menu.close();
            }
        }
        if loop_range.is_some() {
            menu.separator();
            if menu.button("Stop looping").clicked() {
                v.s.set_loop(v.player, None);
                menu.close();
            }
        }
    });
    if let Some(lp) = loop_range {
        let x = |sec: f64| egui::lerp(seek.x_range(), (sec / duration).clamp(0., 1.) as f32);
        let band = Rect::from_min_max(
            pos2(x(lp.start), cy2 - 5.5),
            pos2(x(lp.end.unwrap_or(duration)), cy2 + 5.5),
        );
        p.rect_filled(band, 0, t.ink(0.14));
        if lp.start > 0. {
            p.vline(band.left(), band.y_range(), (2., t.ink(0.9)));
        }
        if lp.end.is_some() {
            p.vline(band.right(), band.y_range(), (2., t.ink(0.9)));
        }
        let a = if lp.start == 0. {
            "start".into()
        } else {
            time(lp.start)
        };
        let b = lp.end.map_or_else(|| "end".into(), time);
        let text = format!("{a}–{b}");
        let label = p.layout_no_wrap(text, font("Mono", 10.5), t.ink(1.));
        let width = label.size().x + 28.;
        // On narrower bars, float above the transport row so the chip cannot cover Next or Repeat.
        let left = (seek.right() - width).max(mid + 22.);
        let chip = if left >= mid + 105. {
            area(left, seek.top() - 19., width, 18.)
        } else {
            area(left, seek.top() - 56., width, 14.)
        };
        let hit = ui::hit(ui, chip, "loop chip", "Stop looping");
        p.rect_filled(chip, 2, pal().raised);
        p.rect_stroke(
            chip,
            2,
            (1., t.ink(if hit.hovered() { 0.8 } else { 0.45 })),
            egui::StrokeKind::Inside,
        );
        ui::glyph::draw(
            &p,
            area(chip.left() + 5., chip.center().y - 6., 12., 12.),
            "repeat",
            t.ink(1.),
        );
        p.galley(
            pos2(chip.left() + 21., chip.center().y - label.size().y / 2.),
            label,
            t.ink(1.),
        );
        if hit.clicked() {
            v.s.set_loop(v.player, None);
        }
    }
}

#[cfg(test)]
mod player_tests {
    use super::*;
    use crate::{Args, platform::Platform, playback::Session};
    use egui::{Context, Event, Key, Modifiers, PointerButton, Pos2, RawInput, Shape};
    use serde_json::{Value, json};
    use std::sync::Arc;
    use string_audio::{Config, Host, Player, Status, Track};
    use string_platform::{
        errors_log::ErrorLog,
        instance::{self, Claim, Names},
    };

    fn with_bar(test: impl FnOnce(&Context, &mut View<'_>)) {
        struct Quiet;
        impl Host for Quiet {
            fn next_after(&mut self, _: &Track) -> Option<Track> {
                None
            }
            fn event(&mut self, _: string_audio::Event) {}
        }
        let dir = tempfile::tempdir().unwrap();
        let args = Args {
            root: dir.path().into(),
            explicit: true,
            smoke: Some(dir.path().into()),
            quit: false,
            add: None,
            playlist: None,
        };
        let adds = crate::add_work::Adds::new().unwrap();
        let names = Names::custom(&format!("StringBarTest{:x}", rand::random::<u64>()));
        let Claim::First(instance) = instance::claim_quietly(&names).unwrap() else {
            panic!()
        };
        let mut lib = string_core::library::Library::default();
        lib.tracks.push(
            serde_json::from_value(json!({"path":"test.wav","title":"Test","duration":200}))
                .unwrap(),
        );
        lib.tracks.push(
            serde_json::from_value(json!({"path":"next.wav","title":"Next","duration":3600}))
                .unwrap(),
        );
        lib.tracks.push(
            serde_json::from_value(json!({"path":"named.wav","title":"Named","artist":"Ada & Bo","album":"North Lines","duration":100}))
                .unwrap(),
        );
        lib.tracks.push(
            serde_json::from_value(json!({"path":"long.wav","title":"Long","artist":"An Orchestra With A Very Long Name Indeed ".repeat(4),"album":"Far Away","duration":100}))
                .unwrap(),
        );
        let mut s = Session::new(Default::default(), Default::default(), lib);
        assert!(
            s.state
                .queue
                .play_ids(&["test.wav"], 0, Value::Null, &s.models.catalog)
        );
        let ctx = Context::default();
        crate::theme::install(&ctx);
        let mut v = View {
            adds: &adds.input,
            platform: &mut Platform::new(instance, &args, Arc::new(ErrorLog::new(dir.path()))),
            s: &mut s,
            player: &Player::new(
                Config {
                    muted: true,
                    ..Default::default()
                },
                Quiet,
            ),
            st: Status {
                key: Some(0),
                position: 10.,
                duration: Some(200.),
                ..Default::default()
            },
            views: &mut Default::default(),
            covers: &mut ui::covers::CoverCache::new(&ctx),
            viz: &Default::default(),
            scan: &mut Default::default(),
            tint: Tint::Mono,
            mono: true,
            force_mute: true,
        };
        test(&ctx, &mut v);
    }
    fn frame(ctx: &Context, v: &mut View<'_>, events: Vec<Event>) -> (Rect, Vec<Shape>) {
        let mut seek = Rect::NOTHING;
        let out = ctx.run_ui(
            RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1700., 500.))),
                events,
                ..Default::default()
            },
            |ui| {
                let mut bar = ui::child(ui, area(0., 416., 1700., 84.), "bar");
                crate::shell::shortcuts(ui, v);
                show(&mut bar, v);
                seek = ui
                    .ctx()
                    .read_response(
                        bar.scope_id()
                            .with(v.s.bar_song(v.st).and(v.st.key))
                            .with("Seek"),
                    )
                    .unwrap()
                    .rect;
            },
        );
        (seek, out.shapes.into_iter().map(|s| s.shape).collect())
    }
    fn button(at: Pos2, button: PointerButton, pressed: bool) -> Event {
        Event::PointerButton {
            pos: at,
            button,
            pressed,
            modifiers: Modifiers::NONE,
        }
    }
    fn painted(shapes: &[Shape], text: &str) -> bool {
        shapes
            .iter()
            .any(|s| matches!(s, Shape::Text(t) if t.galley.job.text == text))
    }
    #[test]
    fn loop_menu_uses_the_clicked_time_and_the_chip_leaves_the_rail_in_place() {
        with_bar(|ctx, v| {
            let (rail, _) = frame(ctx, v, vec![]);
            let click = |v: &mut View<'_>, at, which| {
                frame(ctx, v, vec![Event::PointerMoved(at)]);
                frame(ctx, v, vec![button(at, which, true)]);
                frame(ctx, v, vec![button(at, which, false)]);
            };
            let centre = |shapes: &[Shape], label: &str| {
                shapes
                    .iter()
                    .find_map(|s| match s {
                        Shape::Text(t) if t.galley.job.text == label => {
                            Some(t.pos + t.galley.size() * 0.5)
                        }
                        _ => None,
                    })
                    .unwrap_or_else(|| panic!("missing {label}"))
            };
            for (fraction, command) in [(0.25, "Start the loop here"), (0.75, "End the loop here")]
            {
                let at = pos2(egui::lerp(rail.x_range(), fraction), rail.center().y);
                click(v, at, PointerButton::Secondary);
                frame(ctx, v, vec![]);
                let (_, menu) = frame(ctx, v, vec![]);
                click(v, centre(&menu, command), PointerButton::Primary);
                assert_eq!(frame(ctx, v, vec![]).0, rail);
            }
            let lp = v.s.loop_for("test.wav").unwrap();
            assert!((lp.start - 50.).abs() < 0.001 && (lp.end.unwrap() - 150.).abs() < 0.001);
            let (_, shapes) = frame(ctx, v, vec![]);
            let band = Rect::from_min_max(
                pos2(egui::lerp(rail.x_range(), 0.25), rail.center().y - 5.5),
                pos2(egui::lerp(rail.x_range(), 0.75), rail.center().y + 5.5),
            );
            assert!(
                shapes
                    .iter()
                    .any(|s| matches!(s, Shape::Rect(r) if r.rect == band))
            );
            let chip = centre(&shapes, "0:50–2:30");
            assert!(chip.y < rail.top());
            click(v, chip, PointerButton::Primary);
            assert!(v.s.loop_for("test.wav").is_none());
            assert_eq!(frame(ctx, v, vec![]).0, rail);
            v.s.set_loop(v.player, Some((true, 20.)));
            click(v, rail.center(), PointerButton::Secondary);
            frame(ctx, v, vec![]);
            let (_, menu) = frame(ctx, v, vec![]);
            click(v, centre(&menu, "Stop looping"), PointerButton::Primary);
            assert!(v.s.loop_for("test.wav").is_none());
            assert_eq!(v.s.seek_revision, 0);
        });
    }
    #[test]
    fn bar_waits_for_the_engine_key_before_showing_the_selected_title() {
        with_bar(|ctx, v| {
            v.st.key = Some(99);
            assert!(painted(&frame(ctx, v, vec![]).1, "Nothing playing"));
            v.st.key = Some(0);
            assert!(painted(&frame(ctx, v, vec![]).1, "Test"));
        });
    }
    fn click(ctx: &Context, v: &mut View<'_>, at: Pos2, which: PointerButton) {
        frame(ctx, v, vec![Event::PointerMoved(at)]);
        frame(ctx, v, vec![button(at, which, true)]);
        frame(ctx, v, vec![button(at, which, false)]);
    }
    /// The middle of `part` as the bar paints it, inside the line that reads `line`.
    fn middle(shapes: &[Shape], line: &str, part: &str) -> Pos2 {
        let from = line[..line.find(part).unwrap()].chars().count();
        shapes
            .iter()
            .find_map(|s| match s {
                Shape::Text(t) if t.galley.job.text == line => {
                    let x = |n| {
                        let at = t.galley.pos_from_cursor(egui::text::CCursor::new(n));
                        t.pos.x + at.left()
                    };
                    Some(pos2(
                        (x(from) + x(from + part.chars().count())) / 2.,
                        t.pos.y + t.galley.size().y / 2.,
                    ))
                }
                _ => None,
            })
            .unwrap_or_else(|| panic!("missing {line}"))
    }
    fn play(v: &mut View<'_>, id: &str) {
        v.s.play_ids(v.player, &[id], 0, Value::Null);
        v.st.key = Some(1);
        assert_eq!(v.s.bar_song(v.st).unwrap().id, id);
    }
    #[test]
    fn the_artist_and_album_in_the_bar_open_their_pages() {
        const LINE: &str = "Ada & Bo · North Lines";
        with_bar(|ctx, v| {
            play(v, "named.wav");
            let song = v.s.bar_song(v.st).unwrap();
            let (artist, album) = (song.artist_key.clone(), song.album_key.clone());
            let (_, shapes) = frame(ctx, v, vec![]);
            for (at, page) in [
                (middle(&shapes, LINE, "Ada & Bo"), Route::Artist(artist)),
                (middle(&shapes, LINE, "North Lines"), Route::Album(album)),
                (middle(&shapes, "Named", "Named"), Route::Songs),
                (pos2(46., 458.), Route::Songs),
            ] {
                v.go(Route::Home);
                v.views.reveal_id = None;
                click(ctx, v, at, PointerButton::Primary);
                assert_eq!(v.views.history.current, page);
                let song = (page == Route::Songs).then_some("named.wav");
                assert_eq!(v.views.reveal_id.as_deref(), song);
            }
        });
    }
    #[test]
    fn a_name_in_the_bar_lights_up_under_the_pointer_and_keeps_the_song_menu() {
        // The open menu is shared by the whole process: one test at a time.
        let _turn = crate::playlist_art::TEST_TURN
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        const LINE: &str = "Ada & Bo · North Lines";
        with_bar(|ctx, v| {
            play(v, "named.wav");
            let (_, shapes) = frame(ctx, v, vec![]);
            let lit = |shapes: &[Shape]| {
                shapes
                    .iter()
                    .filter(|s| matches!(s, Shape::Text(t) if t.galley.job.text == LINE && t.fallback_color == pal().text))
                    .count()
            };
            let (artist, title) = (
                middle(&shapes, LINE, "Ada & Bo"),
                middle(&shapes, "Named", "Named"),
            );
            for (at, on) in [(title, 0), (artist, 1)] {
                frame(ctx, v, vec![Event::PointerMoved(at)]);
                assert_eq!(lit(&frame(ctx, v, vec![]).1), on);
            }
            v.go(Route::Home);
            ui::menus::close_menu();
            click(ctx, v, artist, PointerButton::Secondary);
            assert!(ui::menus::is_open(), "the song's own menu");
            assert_eq!(v.views.history.current, Route::Home);
            ui::menus::close_menu();
        });
    }
    #[test]
    fn a_name_the_bar_has_no_page_or_room_for_is_not_a_link() {
        with_bar(|ctx, v| {
            // no artist and no album: the line shows the song, as the rest of the corner does
            let (_, shapes) = frame(ctx, v, vec![]);
            let at = middle(&shapes, "Unknown artist", "Unknown artist");
            v.go(Route::Home);
            click(ctx, v, at, PointerButton::Primary);
            assert_eq!(v.views.history.current, Route::Songs);
            // a name cut short reaches the end of its room and no further: the heart after it stays the heart
            play(v, "long.wav");
            let artist = v.s.bar_song(v.st).unwrap().artist_key.clone();
            let (_, shapes) = frame(ctx, v, vec![]);
            let line = shapes
                .iter()
                .find_map(|s| match s {
                    Shape::Text(t) if t.galley.job.text.ends_with("Far Away") => {
                        assert!(t.galley.elided);
                        Some(t.galley.rect.translate(t.pos.to_vec2()))
                    }
                    _ => None,
                })
                .unwrap();
            for (at, page) in [
                (
                    pos2(line.right() - 3., line.center().y),
                    Route::Artist(artist),
                ),
                (pos2(line.right() + 13. + 16., 458.), Route::Home),
            ] {
                v.go(Route::Home);
                click(ctx, v, at, PointerButton::Primary);
                assert_eq!(v.views.history.current, page);
            }
            assert!(!v.s.field("liked")["long.wav"].is_null());
        });
    }
    #[test]
    fn seek_drag_previews_time_and_commits_once_on_release() {
        with_bar(|ctx, v| {
            let (r, _) = frame(ctx, v, vec![]);
            let at = |f| pos2(egui::lerp(r.x_range(), f), r.center().y);
            frame(ctx, v, vec![Event::PointerMoved(at(0.25))]);
            frame(ctx, v, vec![button(at(0.25), PointerButton::Primary, true)]);
            let (_, shapes) = frame(ctx, v, vec![Event::PointerMoved(at(0.5))]);
            assert_eq!(v.s.seek_revision, 0, "the pointer is still down");
            assert!(painted(&shapes, "1:40"));
            frame(
                ctx,
                v,
                vec![
                    Event::PointerMoved(at(1.2)),
                    button(at(1.2), PointerButton::Primary, false),
                ],
            );
            assert_eq!(v.s.seek_revision, 1);
            assert_eq!(v.s.seek_position, 200.);
            frame(ctx, v, vec![]);
            assert_eq!(v.s.seek_revision, 1);
        });
    }
    #[test]
    fn review_releasing_a_seek_on_the_next_track_keeps_its_position() {
        with_bar(|ctx, v| {
            let (r, _) = frame(ctx, v, vec![]);
            let start = r.center();
            let end = pos2(r.right(), start.y);
            frame(
                ctx,
                v,
                vec![
                    Event::PointerMoved(start),
                    button(start, PointerButton::Primary, true),
                ],
            );
            frame(ctx, v, vec![Event::PointerMoved(end)]);
            v.s.play_ids(v.player, &["next.wav"], 0, Value::Null);
            v.st.key = Some(1);
            v.st.duration = Some(3600.);
            v.st.position = 0.;
            assert_eq!(v.s.bar_song(v.st).unwrap().id, "next.wav");
            frame(ctx, v, vec![button(end, PointerButton::Primary, false)]);
            assert_eq!(v.s.state.queue.pos(), 0.);
            assert_eq!(v.s.seek_revision, 0);
        });
    }

    #[test]
    fn spectrum_switch_controls_the_painted_bars() {
        with_bar(|ctx, v| {
            for (on, count) in [(true, 18), (false, 0)] {
                v.s.set_setting("viz", on.into());
                let (_, shapes) = frame(ctx, v, vec![]);
                let bars = shapes.iter().filter(|s| matches!(s,Shape::Rect(r) if (r.rect.width()-2.2).abs()<0.001 && (r.rect.height()-2.).abs()<0.001)).count();
                assert_eq!(bars, count);
            }
        });
    }
    #[test]
    fn volume_keys_start_at_zero_while_muted() {
        with_bar(|ctx, v| {
            for (key, vol, muted) in [(Key::ArrowDown, 0., true), (Key::ArrowUp, 0.05, false)] {
                v.s.set_field("muted", true.into());
                v.s.set_field("vol", 0.8.into());
                frame(
                    ctx,
                    v,
                    vec![Event::Key {
                        key,
                        physical_key: None,
                        pressed: true,
                        repeat: false,
                        modifiers: Modifiers::CTRL,
                    }],
                );
                assert_eq!((v.s.volume(), v.s.muted()), (vol, muted));
            }
        });
    }
}
