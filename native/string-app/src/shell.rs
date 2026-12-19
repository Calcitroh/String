use crate::{
    player_bar,
    route::Route,
    screens,
    theme::{look, themes, *},
    ui::{self, area, child},
    view::{Overlay, View},
};
use egui::{Key, Modifiers, Rect, Ui, pos2, vec2};
pub fn shortcuts(ui: &Ui, v: &mut View<'_>) {
    let ctx = ui.ctx();
    let key = |m, k| ctx.input_mut(|i| i.consume_key(m, k));
    let no = Modifiers::NONE;
    // egui lets go of a text box's focus as Escape comes in, before this runs: whether one was being typed in is
    // last frame's answer.
    let typed_id = egui::Id::unique("shell typing last frame");
    let typed_before = ctx.data(|d| d.get_temp::<bool>(typed_id)).unwrap_or(false);
    let typing_now = ctx.text_edit_focused(); // read outside `data_mut`: egui's lock isn't reentrant
    ctx.data_mut(|d| d.insert_temp(typed_id, typing_now));
    if crate::screens::recap::is_open(v) {
        crate::screens::recap::keys(ctx, v);
        return;
    }
    if ui::menus::takes_keys(ctx) {
        return;
    }
    let typing = ctx.text_edit_focused();
    // A dialog (a question, Edit info, deleting an account) has the keys: Escape is its Cancel, and nothing behind it
    // plays, skips or navigates. Escape in a text box still only leaves the box, as it always has, so a draft in
    // Edit info isn't thrown away by the key that only meant "done typing".
    if ctx.memory(|m| m.top_modal_layer().is_some()) {
        // A held Escape repeats, and every repeat would be a new Cancel: the press that only left the text box would
        // close Edit info a moment later. Only a new press closes a dialog.
        ui::panel::drop_repeats(ctx, &[Key::Escape]);
        if (typing || typed_before) && key(no, Key::Escape) {
            ctx.memory_mut(|m| m.stop_text_input());
        }
        return;
    }
    let back = ctx.input(|i| i.pointer.button_released(egui::PointerButton::Extra1))
        || (!typing && key(Modifiers::ALT, Key::ArrowLeft));
    let forward = ctx.input(|i| i.pointer.button_released(egui::PointerButton::Extra2))
        || (!typing && key(Modifiers::ALT, Key::ArrowRight));
    if back || forward {
        if back && v.views.history.has_back() {
            v.views.history.back();
            v.route_changed();
        } else if forward && v.views.history.has_forward() {
            v.views.history.forward();
            v.route_changed();
        }
        return;
    }
    if key(no, Key::Escape) {
        let search = egui::Id::unique("global search");
        if ctx.memory(|m| m.has_focus(search) || m.had_focus_last_frame(search)) {
            v.views.query.clear();
            ctx.memory_mut(|m| m.surrender_focus(search));
            if v.views.history.current == Route::Search && v.views.history.has_back() {
                v.views.history.back();
                v.route_changed();
            }
            return;
        }
        let filter = match v.views.history.current {
            Route::Songs => Some("Filter songs"),
            Route::Liked => Some("Filter liked songs"),
            _ => None,
        };
        if !v.views.filter.is_empty()
            && filter.is_some_and(|hint| {
                ctx.memory(|m| m.had_focus_last_frame(egui::Id::unique(("library filter", hint))))
            })
        {
            v.views.filter.clear();
        }
        if v.views.adding_playlist {
            v.views.adding_playlist = false;
        } else if v.views.queue {
            v.views.queue = false;
        } else if v.views.overlay.take().is_none() {
            ctx.memory_mut(|m| m.stop_text_input());
        }
        return;
    }
    if v.views.adding_playlist || v.views.close_failed {
        return;
    }
    if typing {
        return;
    }
    if key(Modifiers::CTRL, Key::F) || key(no, Key::Slash) {
        v.views.search_focus = v.views.overlay.is_none();
        return;
    }
    if key(no, Key::Space) {
        v.s.toggle(v.player);
    } else if key(Modifiers::CTRL, Key::ArrowLeft) {
        v.s.previous(v.player);
    } else if key(Modifiers::CTRL, Key::ArrowRight) {
        v.s.next(v.player);
    } else if key(no, Key::ArrowLeft) {
        v.s.seek(v.player, v.st.position - 5.);
    } else if key(no, Key::ArrowRight) {
        v.s.seek(v.player, v.st.position + 5.);
    } else if key(Modifiers::CTRL, Key::ArrowUp) {
        v.volume(v.s.audible_volume() + 0.05);
    } else if key(Modifiers::CTRL, Key::ArrowDown) {
        v.volume(v.s.audible_volume() - 0.05);
    } else if key(no, Key::M) {
        v.mute();
    } else if key(no, Key::S) {
        v.shuffle();
    } else if key(no, Key::R) {
        v.repeat();
    } else if key(no, Key::L) {
        v.like_current();
    } else if key(no, Key::Q) {
        v.views.queue = !v.views.queue;
    } else if key(no, Key::F) {
        v.record(Overlay::Record);
    } else if key(no, Key::Y) {
        v.record(Overlay::Lyrics);
    } else if key(no, Key::OpenBracket) && v.s.bar_song(v.st).is_some() {
        v.s.set_loop(v.player, Some((true, v.st.position)));
    } else if key(no, Key::CloseBracket) && v.s.bar_song(v.st).is_some() {
        v.s.set_loop(v.player, Some((false, v.st.position)));
    } else if key(no, Key::Backslash) {
        v.s.set_loop(v.player, None);
    }
}
pub fn show(ui: &mut Ui, v: &mut View<'_>) {
    crate::screens::settings::flush_pending(v);
    // the person's own look.css: "Use my look.css" is on unless turned off, as in 1.x
    look::frame(ui.ctx(), v.s.setting("look").as_bool().unwrap_or(true));
    // the theme's own logo and picture, under the person's look
    look::set_theme(themes::current());
    ui::set_tint(ui.ctx(), v.tint);
    let _labels = ui::labels::begin(ui.ctx());
    let _images = ui::images::begin();
    screens::dupes::settle(v);
    ui::library_motion::Motion::begin_frame(ui.ctx(), &v.views.history.current);
    let r = ui.max_rect();
    let main = Rect::from_min_max(r.min, pos2(r.right(), r.bottom() - BAR));
    if v.views.overlay.is_some() {
        screens::now_playing::show(&mut child(ui, main, "np"), v);
    } else {
        let side = if r.width() < 950. { 188. } else { SIDE };
        let side_rect = area(r.left(), r.top(), side, main.height());
        sidebar(&mut child(ui, side_rect, "sidebar"), v);
        let body = area(
            side_rect.right(),
            main.top(),
            main.width() - side,
            main.height(),
        );
        // the look's picture behind the pages (1.x's #main)
        look::paint_main(ui.painter(), body);
        screens::detail::backdrop(ui, v, body);
        topbar(
            &mut child(
                ui,
                area(body.left(), body.top(), body.width(), 58.),
                "topbar",
            ),
            v,
        );
        let content = area(
            body.left() + 29.,
            body.top() + 72.,
            body.width() - 58.,
            body.height() - 83.,
        );
        screens::show(
            &mut child(ui, content, ("screen", v.views.history.current.path())),
            v,
        );
    }
    player_bar::show(
        &mut child(ui, area(r.left(), main.bottom(), r.width(), BAR), "player"),
        v,
    );
    if v.views.queue {
        ui::queue_drawer::show(ui, v, main);
    }
    ui::edit_info::show(ui.ctx(), v);
    crate::screens::recap::show(ui.ctx(), v);
    ui::credit::show(ui.ctx(), v);
    ui::menus::overlay(ui, v);
    v.views.toast.show(ui.ctx());
}
fn sidebar(ui: &mut Ui, v: &mut View<'_>) {
    let r = ui.max_rect();
    let p = ui.painter().clone();
    let t = v.tint;
    let theme = themes::current();
    match theme.side {
        // rgb(4 4 5) with a faint light from the top, as the web version's sidebar
        themes::Fill::Own => {
            p.rect_filled(r, 0, pal().deep);
            ui::gradient(
                &p,
                r.with_max_y(r.top() + 220.),
                white(0.02),
                egui::Color32::TRANSPARENT,
                false,
            );
        }
        themes::Fill::Stops(stops) => ui::stops(&p, r, stops),
    }
    p.vline(
        r.right() - 1.,
        r.y_range(),
        (1., theme.side_line.unwrap_or(pal().hair)),
    );
    // the logo box (1.x's .brand): the person's own picture from their look, if any, then String's logo unless the
    // look hides it: the logo as a small record that turns while music plays, then S T R I N G with a soft halo
    let brand = look::brand();
    look::paint_brand(
        &p,
        area(r.left(), r.top(), r.width(), brand.height),
        brand.pad,
    );
    let x = r.left() + brand.pad[3];
    let y = r.top() + brand.pad[0] + (brand.height - brand.pad[0] - brand.pad[2]) / 2.;
    if brand.wire {
        // It turns with the Now Playing record and coasts to a stop on pause; the app redraws while the record turns.
        let (c, radius) = (pos2(x + 16., y), 14.);
        ui::glow(
            &p,
            Rect::from_center_size(c, vec2(2. * radius, 2. * radius)),
            radius,
            10.,
            t.ink(0.16),
        );
        v.viz.logo.paint(&p, c, radius, v.viz.spin(), t.ink(0.35));
        if v.viz.turning() {
            ui::next_frame(ui.ctx());
        }
    }
    if brand.name {
        ui::glowing(
            &p,
            area(x + 46., y - 8., 150., 20.),
            "STRING",
            "HUD",
            15.,
            5.7,
            pal().text,
            egui::Align2::LEFT_CENTER,
            (20., 0.4, t),
        );
    }
    // the page list starts below the logo box: 62 px in String's own look
    let top = r.top() + brand.height;
    let today =
        v.s.listening
            .days()
            .get(&chrono::Local::now().date_naive())
            .map_or(0., |d| d.s);
    let nav = navigation(ui, &v.s.models, today, v.views.isolator.badge());
    // rows 38 px tall, 1 px apart; in String's own theme the one open is lit by a tint fading to the right and a
    // glowing edge; a theme with boxed buttons draws a box in each row, 5 px apart, the open one lighter
    let boxed = matches!(theme.nav, themes::Nav::Boxed { .. });
    for (idx, item) in nav.rows.iter().enumerate() {
        let route = &item.route;
        let row = area(r.left() + 10., top + idx as f32 * 39., r.width() - 21., 38.);
        let res = ui::hit(ui, row, item.path.as_str(), route.title());
        let on = &v.views.history.current == route;
        let light = ui::feedback(&res, res.hovered() || res.has_focus());
        match theme.nav {
            themes::Nav::Glow => {
                if on {
                    ui::gradient(&p, row, t.ink(0.12), egui::Color32::TRANSPARENT, true);
                    let at = ui::library_motion::Motion::current(ui.ctx()).marker(
                        ui.ctx(),
                        ui.scope_id().with("nav cursor"),
                        vec2(0., row.top() - top),
                    );
                    let edge = area(row.left(), top + at.y + 9., 2., 20.);
                    ui::glow(&p, edge, 1., 10., t.ink(0.5));
                    p.rect_filled(edge, 0, t.ink(1.));
                } else if light > 0. {
                    p.rect_filled(row, 0, white(0.045 * light));
                }
            }
            themes::Nav::Boxed {
                fill,
                open,
                edge,
                radius,
            } => {
                let fill = if on {
                    open
                } else {
                    fill.lerp_to_gamma(open, 0.5 * light)
                };
                p.rect(
                    row.shrink2(vec2(0., 2.)),
                    radius,
                    fill,
                    (1., edge),
                    egui::StrokeKind::Inside,
                );
            }
        }
        let color = if on {
            t.ink(1.)
        } else if boxed {
            pal().text
        } else {
            pal().muted.lerp_to_gamma(pal().text, light)
        };
        ui::glyph::draw(
            &p,
            area(row.left() + 12., row.center().y - 8., 16., 16.),
            item.icon,
            color,
        );
        // The HUD capitals sit two points above the centre of their line box.
        ui::spaced(
            &p,
            area(row.left() + 40., row.top() + 2., 120., 38.),
            &item.title,
            "HUD",
            11.5,
            1.84,
            color,
            egui::Align2::LEFT_CENTER,
        );
        ui::spaced(
            &p,
            area(row.right() - 72., row.top(), 60., 38.),
            &item.count,
            "Mono",
            10.5,
            0.,
            if on {
                pal().secondary
            } else if boxed {
                pal().muted
            } else {
                pal().faint.lerp_to_gamma(pal().muted, 0.6 + light * 0.4)
            },
            egui::Align2::RIGHT_CENTER,
        );
        if res.clicked() {
            v.go(route.clone());
        }
    }
    ui::side_playlists::show(
        ui,
        v,
        Rect::from_min_max(
            pos2(r.left(), (top + 293.).min(r.bottom() - 40.)),
            pos2(r.right(), r.bottom() - 40.),
        ),
    );
    p.hline(r.x_range(), r.bottom() - 40., (1., pal().hair));
    ui::label(
        &p,
        area(x, r.bottom() - 32., r.width() - 40., 18.),
        &nav.library,
        "Mono",
        10.5,
        pal().faint,
    );
}

struct NavItem {
    route: Route,
    icon: &'static str,
    count: String,
    title: String,
    path: String,
}

struct Navigation {
    rows: [NavItem; 7],
    library: String,
}

// Names and counts are steady while a song plays. Check the local date and
// current badge on every pass, but format the labels only when they change.
fn navigation(
    ui: &Ui,
    models: &crate::model::Models,
    today: f64,
    badge: &'static str,
) -> std::sync::Arc<Navigation> {
    let songs = models.songs.len();
    let albums = models.catalog.albums.len();
    let artists = models.named_artists();
    let liked = models.liked.len();
    let seconds = today.round() as u64;
    let revision = egui::Id::unique((
        songs,
        albums,
        artists,
        liked,
        models.duration.to_bits(),
        seconds > 0,
        seconds / 60,
        badge,
    ));
    screens::library::cached(ui, "navigation labels", revision, || Navigation {
        rows: [
            (Route::Home, "home", String::new()),
            (Route::Songs, "music", songs.to_string()),
            (Route::Albums, "grid", albums.to_string()),
            (Route::Artists, "user", artists.to_string()),
            (Route::Liked, "heart", liked.to_string()),
            (Route::Stats, "chart", short_time(seconds)),
            (Route::Isolator, "sliders", badge.into()),
        ]
        .map(|(route, icon, count)| NavItem {
            path: route.path(),
            title: route.title().to_uppercase(),
            route,
            icon,
            count,
        }),
        library: format!(
            "{} · {}",
            screens::library::count(songs, "song"),
            screens::library::duration(models.duration)
        ),
    })
}

/// Today's listening for the sidebar, as the web version writes it: "1H 30M", "45M", "<1M".
fn short_time(s: u64) -> String {
    let (h, m) = (s / 3600, s % 3600 / 60);
    match (s, h, m) {
        (0, ..) => String::new(),
        (1..60, ..) => "<1M".into(),
        (_, 0, m) => format!("{m}M"),
        (_, h, 0) => format!("{h}H"),
        (_, h, m) => format!("{h}H {m}M"),
    }
}
fn topbar(ui: &mut Ui, v: &mut View<'_>) {
    let r = ui.max_rect();
    let y = r.top() + 30.;
    let x = r.left() + 22.;
    // as the web version's top bar: round back and forward buttons on a dark disc (faded while there's nowhere to
    // go), then a 380 px search field, nearly black
    for (i, icon, name, on) in [
        (0, "back", "Back", v.views.history.has_back()),
        (1, "fwd", "Forward", v.views.history.has_forward()),
    ] {
        let b = area(x + i as f32 * 40., y - 16., 32., 32.);
        ui.painter()
            .circle_filled(b.center(), 16., egui::Color32::from_black_alpha(115));
        let res = ui::round_btn(ui, b, icon, name, false, false, v.tint);
        if !on {
            ui.painter().circle_filled(
                b.center(),
                16.,
                tone(egui::Color32::from_rgba_premultiplied(4, 4, 5, 170)),
            );
        }
        if res.clicked() && on {
            if i == 0 {
                v.views.history.back()
            } else {
                v.views.history.forward()
            }
            v.route_changed();
        }
    }
    let gear = area(r.right() - 54., y - 16., 32., 32.);
    let version = ui.painter().text(
        gear.left_center() - vec2(6., 0.),
        egui::Align2::RIGHT_CENTER,
        concat!("v", env!("CARGO_PKG_VERSION")),
        font("Mono", 11.),
        pal().muted,
    );
    let scan = v.scan.status();
    let gap = if scan.is_some() { 208. } else { 16. };
    let rect = area(
        x + 86.,
        y - 19.,
        (version.left() - gap - (x + 86.)).clamp(175., 380.),
        38.,
    );
    // nearly black with a hairline, unless the theme has its own
    let (fill, line) = themes::current()
        .search
        .unwrap_or((egui::Color32::from_rgb(2, 2, 3), pal().hair2));
    ui.painter()
        .rect(rect, 19, fill, (1., line), egui::StrokeKind::Inside);
    ui::glyph::draw(
        ui.painter(),
        area(rect.left() + 11., y - 8., 16., 16.),
        "search",
        pal().muted,
    );
    let edit = ui.put(
        rect.shrink2(vec2(12., 4.)).with_min_x(rect.left() + 35.),
        egui::TextEdit::singleline(&mut v.views.query)
            .id(egui::Id::unique("global search"))
            .hint_text("Search songs, albums, artists")
            // centred on the magnifier: a text field otherwise sits at the top of its 30 px box
            .align(egui::Align2::LEFT_CENTER)
            .frame(egui::Frame::NONE),
    );
    if std::mem::take(&mut v.views.search_focus) {
        edit.request_focus();
        if let Some(mut state) = egui::TextEdit::load_state(ui.ctx(), edit.id) {
            state
                .cursor
                .set_char_range(Some(egui::text::CCursorRange::select_all_str(
                    &v.views.query,
                )));
            egui::TextEdit::store_state(ui.ctx(), edit.id, state);
        }
    }
    if edit.changed() && v.views.history.current != Route::Search {
        v.go(Route::Search);
    }
    if edit.lost_focus()
        && ui.input(|i| i.key_pressed(Key::Enter))
        && v.views.history.current == Route::Search
    {
        screens::search::enter(ui, v);
        v.views.selection = Default::default();
    }
    if let Some(status) = scan {
        ui::label(
            ui.painter(),
            area(
                rect.right() + 14.,
                y - 10.,
                version.left() - rect.right() - 28.,
                20.,
            ),
            &status,
            "Mono",
            11.,
            pal().muted,
        );
    }
    let menu = ui::round_btn(
        ui,
        gear,
        "gear",
        "Profile and settings",
        matches!(
            v.views.history.current,
            Route::Profile
                | Route::People
                | Route::PublicProfile(_)
                | Route::ProfileDemo
                | Route::ProfilePreview
                | Route::Settings
        ),
        false,
        v.tint,
    );
    match v.views.profile.menu.take() {
        Some(true) => egui::Popup::open_id(ui.ctx(), egui::Popup::default_response_id(&menu)),
        Some(false) => egui::Popup::close_id(ui.ctx(), egui::Popup::default_response_id(&menu)),
        None => {}
    }
    egui::Popup::menu(&menu)
        .frame(screens::profile::menu_frame())
        .width(196.)
        .show(|ui| {
            ui.spacing_mut().item_spacing.y = 0.;
            for (icon, label, route) in [
                ("user", "My profile", Route::Profile),
                ("globe", "People", Route::People),
                ("gear", "Settings", Route::Settings),
            ] {
                if screens::profile::menu_row(ui, icon, label, v.tint) {
                    v.go(route);
                    ui.close();
                }
            }
        });
}

#[test]
fn navigation_tracks_rounding_badges_counts_duration_and_midnight() {
    use std::sync::Arc;
    let ctx = egui::Context::default();
    let out = ctx.run_ui(Default::default(), |ui| {
        let mut m = crate::model::Models::default();
        let empty = navigation(ui, &m, 0., "");
        assert_eq!(empty.rows[5].count, "");
        assert!(Arc::ptr_eq(&empty, &navigation(ui, &m, 0.49, "")));
        let first = navigation(ui, &m, 0.5, "");
        assert_eq!(first.rows[5].count, "<1M");
        assert!(Arc::ptr_eq(&first, &navigation(ui, &m, 59.49, "")));
        assert_eq!(navigation(ui, &m, 59.5, "").rows[5].count, "1M");
        assert_eq!(navigation(ui, &m, 3599.5, "").rows[5].count, "1H");
        assert_eq!(navigation(ui, &m, 3660., "").rows[5].count, "1H 1M");
        assert_eq!(navigation(ui, &m, 3660., "ON").rows[6].count, "ON");
        m.songs = Arc::from(["song".into()]);
        assert_eq!(navigation(ui, &m, 3660., "ON").rows[1].count, "1");
        m.liked = m.songs.clone();
        assert_eq!(navigation(ui, &m, 3660., "ON").rows[4].count, "1");
        m.duration = 120.;
        assert_eq!(
            navigation(ui, &m, 3660., "ON").library,
            "1 song · 2 min 0 sec"
        );
        let next = navigation(ui, &m, 0., "ON");
        assert_eq!(next.rows[5].count, "");
        for item in &next.rows {
            let scope = ui.scope_id();
            assert_eq!(
                scope.with(item.route.path()),
                scope.with(item.path.as_str())
            );
            assert_eq!(item.title, item.route.title().to_uppercase());
        }
    });
    out.drop_without_applying_deltas();
}
