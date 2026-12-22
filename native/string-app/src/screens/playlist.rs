//! A playlist's page: its cover, its songs with the day each was added, the filter, and reordering by drag.
use crate::{
    model::{Ids, norm},
    route::Route,
    theme::*,
    ui::{
        self, area,
        covers::Size,
        glyph,
        menus::{self, Origin, caps},
        side_playlists::Mosaic,
    },
    view::View,
};
use egui::{
    Align2, Color32, Key, Painter, Pos2, Rangef, Rect, Sense, StrokeKind, Ui, Vec2, epaint::Shadow,
    pos2, vec2,
};
use serde_json::json;
use std::sync::{Arc, Mutex};
use string_core::queue::SongId;

struct Page {
    key: String,
    revision: u64,
    filter: String,
    /// Place of each visible row in the original playlist, including gaps.
    places: Vec<usize>,
    added: Arc<[i64]>,
    ids: Ids,
    mosaic: Mosaic,
    /// Entries in the playlist, and how many of them the library still has.
    total: usize,
    have: usize,
    duration: f64,
    /// The rows being dragged to a new place.
    drag: Vec<usize>,
    scroll: Option<f32>,
}
static PAGE: Mutex<Option<Page>> = Mutex::new(None);
const HERO: f32 = 262.;
const ACTIONS: f32 = 80.;
const HEAD: f32 = 40.;

fn build(s: &crate::playback::Session, key: &str, filter: String) -> Page {
    let q = norm(&filter);
    let terms: Vec<_> = q.split_whitespace().collect();
    let list = s.models.playlists.iter().find(|p| p.id == key);
    let mut all = list.map(|p| &p.ids);
    let capacity = all.filter(|_| terms.is_empty()).map_or(0, |ids| ids.len());
    let (mut total, mut have, mut duration) = (0, 0, 0.);
    let mut places = Vec::with_capacity(capacity);
    let mut added = Vec::with_capacity(capacity);
    let mut matched = Vec::new();
    for (place, id, at) in s.playlist_rows(key) {
        total += 1;
        let Some(song) = s.models.by_id.get(id) else {
            continue;
        };
        have += 1;
        duration += song.duration;
        if !song.matches_terms(&terms) {
            continue;
        }
        // Most pages show the model's list unchanged. Allocate another
        // row list only when the filter actually skips a song.
        if let Some(ids) = all
            && ids.get(places.len()) != Some(&song.id)
        {
            matched.extend_from_slice(&ids[..places.len()]);
            all = None;
        }
        if all.is_none() {
            matched.push(song.id.clone());
        }
        places.push(place);
        added.push(at);
    }
    let ids: Ids = match all {
        Some(ids) if ids.len() == places.len() => ids.clone(),
        Some(ids) => ids[..places.len()].into(),
        None => matched.into(),
    };
    let pic = list.and_then(|p| p.pic.clone());
    Page {
        key: key.into(),
        revision: s.models.playlist_content_revision,
        filter,
        mosaic: Mosaic::new(&s.models, &ids, pic, key),
        ids,
        added: added.into(),
        places,
        total,
        have,
        duration,
        drag: vec![],
        scroll: None,
    }
}

struct Cols {
    num: Rangef,
    title: Rangef,
    album: Option<Rangef>,
    extra: Option<Rangef>,
    like: Rangef,
    dur: Rangef,
    more: Rangef,
}
fn cols(left: f32, w: f32) -> Cols {
    if w < 640. {
        let mut x = left + 10.;
        let mut take = |width: f32| {
            let r = Rangef::new(x, x + width);
            x += width + 12.;
            r
        };
        let title = (w - 20. - 36. - 40. - 56. - 32. - 48.).max(140.);
        return Cols {
            num: take(36.),
            title: take(title),
            album: None,
            extra: None,
            like: take(40.),
            dur: take(56.),
            more: take(32.),
        };
    }
    // The same places as every other list of songs.
    let [album, date, like] = ui::songs::columns_at(w);
    let at = |from: f32, to: f32| Rangef::new(left + from, left + to);
    Cols {
        num: at(10., 54.),
        title: at(66., album - 8.),
        album: Some(at(album, date - 6.)),
        extra: Some(at(date, like - 6.)),
        like: at(like, like + 30.),
        dur: at(w - 104., w - 58.),
        more: at(w - 46., w - 10.),
    }
}
/// The column names, as over every other list of songs.
fn header(p: &Painter, r: Rect, c: &Cols) {
    let y = r.top() + 18.;
    let word = |x: f32, anchor: Align2, text: &str| {
        p.text(pos2(x, y), anchor, text, font("Mono", 10.), pal().muted);
    };
    word(c.num.center() - 4., Align2::LEFT_CENTER, "#");
    word(c.title.min, Align2::LEFT_CENTER, "TITLE");
    if let Some(a) = c.album {
        word(a.min, Align2::LEFT_CENTER, "ALBUM");
    }
    if let Some(e) = c.extra {
        word(e.min, Align2::LEFT_CENTER, "ADDED");
    }
    word(c.dur.max, Align2::RIGHT_CENTER, "TIME");
    p.hline(r.x_range(), r.top() + 36., (1., pal().hair2));
}
/// Text that acts as a link: brighter and underlined under the pointer. True when clicked.
fn link(
    ui: &mut Ui,
    id: impl egui::AsIdSalt,
    r: Rect,
    text: &str,
    face: &str,
    size: f32,
    c: Color32,
) -> bool {
    let p = ui.painter().clone();
    let width = ui::labels::unwrapped(&p, text, font(face, size), c)
        .size()
        .x
        .min(r.width());
    let hit = Rect::from_min_size(
        pos2(r.left(), r.center().y - size * 0.7),
        vec2(width, size * 1.4),
    );
    let res = ui.interact(hit, ui.scope_id().with(id), Sense::click());
    let hot = res.hovered();
    ui::label(&p, r, text, face, size, if hot { pal().text } else { c });
    if hot {
        p.hline(
            hit.x_range(),
            hit.bottom() - 1.,
            (1., Color32::from_white_alpha(110)),
        );
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    res.clicked()
}
enum Act {
    Play(usize),
    Choose(usize, bool, bool),
    Menu(usize, Pos2),
    Like(SongId),
    Go(Route),
    Drag,
}

pub fn show(ui: &mut Ui, v: &mut View<'_>) {
    let Route::Playlist(key) = v.views.history.current.clone() else {
        return;
    };
    let Some((name, has_pic, cat)) =
        v.s.models
            .playlists
            .iter()
            .find(|p| p.id == key)
            .map(|p| (p.name.clone(), p.pic.is_some(), p.cat))
    else {
        ui.add_space(20.);
        menus::empty_note(ui, "That playlist was deleted");
        return;
    };
    let ctx = ui.ctx().clone();
    let hi = v.tint;
    let old = PAGE.lock().unwrap().take().filter(|p| p.key == key);
    let mut page = match old {
        Some(p)
            if p.revision == v.s.models.playlist_content_revision && p.filter == v.views.filter =>
        {
            p
        }
        // A rebuilt list (another filter included) keeps the chosen songs: the selection follows them by identity.
        _ => build(v.s, &key, v.views.filter.clone()),
    };
    v.views.selection.display(&page.ids, Some(&page.added));
    let n = page.ids.len();
    let ids = page.ids.clone();
    let list_ctx = || json!({"kind":"pl","key":key,"name":name});
    let filtered = !page.filter.trim().is_empty();
    let visible = filtered.then(|| ids.clone());
    let show_list = page.have > 0 || filtered;
    if let Some(id) = v.views.reveal_id.take()
        && let Some(i) = ids.iter().position(|x| x == &id)
    {
        v.views.selection.choose(i, false, false);
        page.scroll = Some((HERO + ACTIONS + i as f32 * ROW - 2. * ROW).max(0.));
    }
    let outer = ui.max_rect();
    let w = outer.width();
    let c = cols(outer.left(), w);
    let now = v.s.state.queue.current_id().cloned();
    let here = menus::is_ctx(v.s.state.queue.context(None), "pl", &key);
    let time = ctx.input(|i| i.time);
    let dragging = !page.drag.is_empty() && egui::DragAndDrop::has_payload_of_type::<Ids>(&ctx);
    let mut act = None;
    let mut drop_at = None;
    let mut scroll = egui::ScrollArea::vertical()
        .id_salt(("playlist", &key))
        .auto_shrink([false, false]);
    if v.platform.suggestions.saved_demo.is_some() {
        scroll = scroll.vertical_scroll_offset(500.);
    } else if let Some(y) = page.scroll.take() {
        scroll = scroll.vertical_scroll_offset(y);
    }
    ui.spacing_mut().item_spacing = Vec2::ZERO;
    let out = scroll.show(ui, |ui| {
        /* ---- the hero ---- */
        let (hero, _) = ui.allocate_exact_size(vec2(w, HERO), Sense::hover());
        let glow = Rect::from_min_max(
            pos2(outer.left() - 29., hero.top() - 14.),
            pos2(outer.right() + 29., hero.bottom()),
        );
        // The cover's blurred light behind the hero, out to the edges of the main area.
        let wide = ctx
            .layer_painter(ui.layer_id())
            .with_clip_rect(Rect::from_min_max(
                pos2(glow.left(), outer.top() - 14.),
                pos2(glow.right(), outer.bottom()),
            ));
        if let Some(tex) = page.mosaic.lead().and_then(|c| {
            let current = v.s.current().is_some_and(|s| &s.cover == c);
            v.covers.playlist_light(c, v.mono.then_some(hi), current)
        }) {
            let mut light = egui::Mesh::with_texture(tex);
            light.reserve_vertices(8);
            light.reserve_triangles(6);
            for (at, alpha) in [(0., 0.), (0.16, 0.9), (0.6, 0.5), (1., 0.)] {
                let y = glow.top() + glow.height() * at;
                let color = Color32::from_white_alpha((alpha * 255.) as u8);
                let n = light.vertices.len() as u32;
                for (x, u) in [(glow.left(), 0.), (glow.right(), 1.)] {
                    light.vertices.push(egui::epaint::Vertex {
                        pos: pos2(x, y),
                        uv: pos2(u, 0.1 + 0.6 * at),
                        color,
                    });
                }
                if n > 0 {
                    light.add_triangle(n - 2, n - 1, n + 1);
                    light.add_triangle(n - 2, n + 1, n);
                }
            }
            wide.add(light);
        }
        let side = if w < 640. { 150. } else { 216. };
        let art = area(hero.left(), hero.bottom() - 26. - side, side, side);
        let p = ui.painter().clone();
        p.add(
            Shadow {
                offset: [0, 30],
                blur: 70,
                spread: 0,
                color: Color32::from_black_alpha(178),
            }
            .as_shape(art, 0),
        );
        page.mosaic
            .paint(&p, art, v.covers, Size::Medium, v.mono.then_some(hi));
        // The cover takes a picture from the PC: a click, or the playlist's menu.
        let cover = ui
            .interact(art, ui.scope_id().with("cover"), Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text(if has_pic {
                "Choose another picture"
            } else {
                "Choose a picture"
            });
        if cover.hovered() || crate::playlist_art::picking() {
            p.rect_filled(art, 1, Color32::from_black_alpha(150));
            glyph::draw(
                &p,
                Rect::from_center_size(art.center() - vec2(0., 12.), Vec2::splat(28.)),
                "image",
                pal().text,
            );
            caps(
                &p,
                art.center() + vec2(0., 18.),
                Align2::CENTER_CENTER,
                if crate::playlist_art::picking() {
                    "Choosing…"
                } else {
                    "Choose picture"
                },
                "HUD",
                10.,
                0.2,
                pal().text,
            );
        }
        if cover.clicked() {
            crate::playlist_art::choose(&ctx, v, &key);
        }
        let x = art.right() + 28.;
        let room = (hero.right() - x).max(40.);
        let meta_y = art.bottom() - 4. - 9.4;
        let mut size = (ctx.content_rect().width() * 0.05).clamp(28., 64.);
        // An album's title: the same weight, its letters as close.
        let fits = |size: f32| ui::labels::unwrapped_spaced(&p, &name, font("Bold", size), -size * 0.02, Color32::WHITE);
        let mut title = fits(size);
        if title.size().x > room {
            size = (size * room / title.size().x).max(28.);
            title = fits(size);
        }
        let title_h = size * 1.02;
        let title_bottom = art.bottom() - 4. - 18.75 - 12.;
        let title_rect = Rect::from_min_size(
            pos2(x, title_bottom - title_h),
            vec2(title.size().x.min(room), title_h),
        );
        let kind = match cat.and_then(|c| v.s.models.playlist_cats.get(c)) {
            Some(c) => format!("Playlist · {}", menus::shown_cat_name(&c.name)),
            None => "Playlist".into(),
        };
        caps(
            &p,
            pos2(x, title_rect.top() - 10. - 5.),
            Align2::LEFT_CENTER,
            &kind,
            "HUD",
            10.5,
            0.2,
            hi.ink(1.),
        );
        p.with_clip_rect(title_rect.expand2(vec2(0., 8.)).intersect(p.clip_rect()))
            .galley(
                pos2(x, title_rect.center().y - title.size().y / 2.),
                title,
                Color32::WHITE,
            );
        let rename = ui
            .interact(title_rect, ui.scope_id().with("rename"), Sense::click())
            .on_hover_cursor(egui::CursorIcon::Text)
            .on_hover_text("Rename");
        if rename.clicked() {
            menus::rename_playlist(v, &key);
        }
        let meta = if page.total == 0 {
            "Empty: add songs from their ⋯ menu, or drag them onto the playlist".to_owned()
        } else {
            let mut m = format!(
                "{}, {}",
                menus::plural(page.total, "song"),
                menus::long(page.duration)
            );
            if page.have < page.total {
                m += &format!(" · {} not found", page.total - page.have);
            }
            m
        };
        ui::label(
            &p,
            area(x, meta_y - 10., room, 20.),
            &meta,
            "Mono",
            12.5,
            pal().secondary,
        );

        /* ---- play, shuffle, more, filter ---- */
        let (bar, _) = ui.allocate_exact_size(vec2(w, ACTIONS), Sense::hover());
        let cy = bar.top() + 34.;
        if ui::play_big(
            ui,
            area(bar.left(), cy - 28., 56., 56.),
            here && v.st.playing,
            hi,
        )
        .clicked()
        {
            menus::play_ctx(v, &list_ctx(), visible.as_ref());
        }
        if ui::icon_btn(
            ui,
            area(bar.left() + 70., cy - 16., 32., 32.),
            "shuffle",
            "Shuffle",
            false,
            hi,
        )
        .clicked()
        {
            menus::shuffle_ctx(v, &list_ctx(), visible.as_ref());
        }
        let more = area(bar.left() + 116., cy - 16., 32., 32.);
        if ui::icon_btn(ui, more, "more", "More", false, hi).clicked() {
            menus::ctx_menu(
                list_ctx(),
                pos2(more.left(), more.bottom() + 4.),
                visible.clone(),
            );
        }
        if show_list {
            let field = area(bar.right() - 220., cy - 16., 220., 32.);
            let id = ui.scope_id().with("filter");
            let focused = ui.memory(|m| m.has_focus(id));
            let p = ui.painter().clone();
            p.rect(
                field,
                16,
                Color32::from_black_alpha(115),
                (1., if focused { hi.ink(0.6) } else { pal().hair2 }),
                StrokeKind::Inside,
            );
            glyph::draw(
                &p,
                area(field.left() + 11., cy - 7., 14., 14.),
                "search",
                pal().faint,
            );
            // In a child, so placing the field leaves this page's own layout where it is.
            let edit = ui::child(ui, field, "filter field").put(
                Rect::from_min_max(
                    pos2(field.left() + 32., field.top() + 5.),
                    pos2(field.right() - 28., field.bottom() - 5.),
                ),
                egui::TextEdit::singleline(&mut v.views.filter)
                    .id(id)
                    .font(font("UI", 12.5))
                    .hint_text("Filter playlist")
                    .frame(egui::Frame::NONE)
                    .align(Align2::LEFT_CENTER),
            );
            if edit.changed() {
                ctx.request_repaint();
            }
            if !v.views.filter.is_empty() {
                let x = Rect::from_center_size(pos2(field.right() - 16., cy), Vec2::splat(26.));
                let clear = ui::hit(ui, x, "clear filter", "Clear");
                if clear.hovered() {
                    p.circle_filled(x.center(), 13., Color32::from_white_alpha(13));
                }
                glyph::draw(
                    &p,
                    Rect::from_center_size(x.center(), Vec2::splat(13.)),
                    "x",
                    if clear.hovered() {
                        pal().text
                    } else {
                        pal().muted
                    },
                );
                if clear.clicked() {
                    v.views.filter.clear();
                    edit.request_focus();
                }
            }
        }
        if !show_list {
            return;
        }

        /* ---- the list ---- */
        let (head, _) = ui.allocate_exact_size(vec2(w, HEAD), Sense::hover());
        header(ui.painter(), head, &c);
        if n == 0 {
            ui.add_space(10.);
            menus::empty_note(ui, "No songs match");
            return;
        }
        let (body, _) = ui.allocate_exact_size(vec2(w, n as f32 * ROW), Sense::hover());
        let clip = ui.clip_rect();
        let first = ((clip.top() - body.top()) / ROW).floor().max(0.) as usize;
        let last = (((clip.bottom() - body.top()) / ROW).ceil().max(0.) as usize).min(n);
        let pointer = ctx.pointer_latest_pos();
        let mut text = ui::labels::RowText::default();
        for (i, entry_id) in page.ids.iter().enumerate().take(last).skip(first) {
            let Some(song) = v.s.models.by_id.get(entry_id) else {
                continue;
            };
            let r = area(body.left(), body.top() + i as f32 * ROW, w, ROW);
            let res = ui.interact(
                r,
                ui.scope_id().with(("row", page.places[i])),
                Sense::click_and_drag(),
            );
            let selected = v.views.selection.indices.contains(&i);
            res.widget_info(|| {
                egui::WidgetInfo::selected(
                    egui::Role::ListBoxOption,
                    true,
                    selected,
                    format!("{} · {}", song.title, song.artist_name()),
                )
            });
            let over = !dragging && ui.rect_contains_pointer(r);
            let is_now = now.as_ref() == Some(entry_id);
            let p = ui.painter().clone();
            if selected {
                p.rect_filled(r, 0, hi.ink(0.1));
                p.vline(r.left() + 1., r.y_range(), (2., hi.ink(0.7)));
            } else if over {
                p.rect_filled(r, 0, Color32::from_white_alpha(11));
            }
            let cy = r.center().y;
            let num = Rect::from_center_size(pos2(c.num.center(), cy), Vec2::splat(30.));
            if over {
                let go = ui::hit(ui, num, ("go", i), "Play");
                glyph::draw(
                    &p,
                    Rect::from_center_size(num.center(), Vec2::splat(16.)),
                    if is_now && here && v.st.playing {
                        "pausef"
                    } else {
                        "playf"
                    },
                    pal().text,
                );
                if go.clicked() {
                    act = Some(Act::Play(i));
                }
            } else if is_now {
                menus::eq_bars(&p, num, v.st.playing, time, hi);
            } else {
                ui::labels::anchored(
                    &p,
                    num.center(),
                    Align2::CENTER_CENTER,
                    text.number(i + 1),
                    font("Mono", 11.),
                    pal().faint,
                );
            }
            let cover = area(c.title.min, cy - 19., 38., 38.);
            ui::sleeve(
                &p,
                cover,
                v.covers
                    .get_row(&song.cover, cover.width(), v.mono.then_some(hi)),
            );
            let x = c.title.min + 50.;
            let room = c.title.max - x;
            ui::label(
                &p,
                area(x, r.top() + 6., room, 21.),
                &song.title,
                "Strong",
                14.,
                if is_now { hi.ink(1.) } else { pal().text },
            );
            let sub = area(x, r.top() + 27., room, 18.);
            if song.artist.is_empty() {
                ui::label(&p, sub, "Unknown artist", "UI", 12., pal().faint);
            } else if link(ui, ("artist", i), sub, &song.artist, "UI", 12., pal().muted) {
                act = Some(Act::Go(Route::Artist(song.artist_key.clone())));
            }
            if let Some(a) = c.album
                && !song.album.is_empty()
                && link(
                    ui,
                    ("album", i),
                    area(a.min, r.top(), a.span(), ROW),
                    &song.album,
                    "UI",
                    13.,
                    pal().muted,
                )
            {
                act = Some(Act::Go(Route::Album(song.album_key.clone())));
            }
            if let Some(e) = c.extra {
                ui::label(
                    &p,
                    area(e.min, r.top(), e.span(), ROW),
                    &ui::row_dates::Detail::Playlist(page.added[i]).text(i),
                    "Mono",
                    11.,
                    ui::row_dates::ink(pal()),
                );
            }
            let liked = menus::is_liked(v.s, entry_id);
            if liked || over {
                let b = Rect::from_center_size(pos2(c.like.center(), cy), Vec2::splat(30.));
                let like = ui::hit(
                    ui,
                    b,
                    ("like", i),
                    if liked {
                        "Remove from Liked"
                    } else {
                        "Add to Liked"
                    },
                );
                if like.hovered() {
                    p.rect(
                        b,
                        0,
                        Color32::from_white_alpha(13),
                        (1., pal().hair),
                        StrokeKind::Inside,
                    );
                }
                let icon = Rect::from_center_size(b.center(), Vec2::splat(13.));
                if liked {
                    crate::screens::cards::lit_heart(&p, icon, hi);
                } else {
                    glyph::draw(
                        &p,
                        icon,
                        "heart",
                        if like.hovered() {
                            pal().text
                        } else {
                            pal().muted
                        },
                    );
                }
                if like.clicked() {
                    act = Some(Act::Like(entry_id.clone()));
                }
            }
            ui::labels::anchored(
                &p,
                pos2(c.dur.max, cy),
                Align2::RIGHT_CENTER,
                if song.duration > 0. {
                    text.duration(song.duration)
                } else {
                    "–"
                },
                font("Mono", 12.),
                pal().muted,
            );
            if over || selected {
                let b = Rect::from_center_size(pos2(c.more.center(), cy), Vec2::splat(30.));
                let more = ui::hit(ui, b, ("more", i), "More");
                if more.hovered() {
                    p.rect(
                        b,
                        0,
                        Color32::from_white_alpha(13),
                        (1., pal().hair),
                        StrokeKind::Inside,
                    );
                }
                glyph::draw(
                    &p,
                    Rect::from_center_size(b.center(), Vec2::splat(16.)),
                    "more",
                    if more.hovered() {
                        pal().text
                    } else {
                        pal().muted
                    },
                );
                if more.clicked() {
                    act = Some(Act::Menu(i, b.right_bottom()));
                }
            }
            if res.double_clicked() {
                act = Some(Act::Play(i));
            } else if res.clicked() {
                let m = ui.input(|s| s.modifiers);
                act = Some(Act::Choose(i, m.ctrl, m.shift));
            }
            if res.secondary_clicked() {
                act = Some(Act::Menu(
                    i,
                    res.interact_pointer_pos().unwrap_or(r.center()),
                ));
            }
            if res.drag_started() {
                if !selected {
                    v.views.selection.choose(i, false, false);
                }
                res.dnd_set_drag_payload(v.views.selection.ids());
                act = Some(Act::Drag);
            }
        }
        if dragging
            && let Some(at) = pointer.filter(|p| body.expand2(vec2(0., ROW / 2.)).contains(*p))
        {
            let k = (((at.y - body.top()) / ROW).round().max(0.) as usize).min(n);
            ui.painter().hline(
                body.x_range(),
                body.top() + k as f32 * ROW,
                (2., hi.ink(1.)),
            );
            drop_at = Some(k);
        }
        if !filtered && page.have > 0 {
            ui.add_space(28.);
            show_suggestions(ui, v, &key, &name, w, hi);
        }
        ui.add_space(20.);
    });

    // The column names stay in view once the list scrolls under them.
    if show_list && out.state.clamped_offset().y > HERO + ACTIONS {
        let pin = area(outer.left(), outer.top(), w, 37.);
        ui.interact(pin, ui.scope_id().with("pinned head"), Sense::click());
        ui.painter()
            .rect_filled(pin, 0, tone(Color32::from_rgba_unmultiplied(5, 5, 6, 235)));
        header(ui.painter(), pin, &c);
    }

    let selected_places = |v: &View<'_>, page: &Page| -> Vec<usize> {
        v.views
            .selection
            .indices
            .iter()
            .filter_map(|&i| page.places.get(i).copied())
            .collect()
    };
    if dragging {
        let (released, down) = ctx.input(|i| (i.pointer.any_released(), i.pointer.any_down()));
        if released {
            if let Some(at) = drop_at {
                let places: Vec<_> = page
                    .drag
                    .iter()
                    .filter_map(|&i| page.places.get(i).copied())
                    .collect();
                let before = page.places.get(at).copied().unwrap_or(page.total);
                v.s.playlist_move(&key, &places, before);
                // Bind the selected rows to their new places, including identical legacy entries.
                let start = at - page.drag.iter().filter(|&&i| i < at).count();
                let next = build(v.s, &key, v.views.filter.clone());
                v.views.selection = Default::default();
                v.views.selection.bind(&next.ids, Some(&next.added));
                for i in start..start + places.len() {
                    v.views.selection.choose(i, true, false);
                }
                *PAGE.lock().unwrap() = Some(next);
                ctx.request_repaint();
                return;
            }
            page.drag.clear();
        } else if !down {
            page.drag.clear();
        }
        ctx.request_repaint();
    } else if !page.drag.is_empty() && !ctx.input(|i| i.pointer.any_down()) {
        page.drag.clear();
    }
    if !ctx.text_edit_focused() && !menus::is_open() && n > 0 {
        let (all, enter, delete) = ctx.input(|i| {
            (
                i.modifiers.ctrl && i.key_pressed(Key::A),
                i.key_pressed(Key::Enter),
                i.key_pressed(Key::Delete),
            )
        });
        if all {
            v.views.selection.indices.extend(0..n);
        }
        if enter && let Some(&row) = v.views.selection.indices.first() {
            act = Some(Act::Play(row));
        }
        if delete && !v.views.selection.indices.is_empty() {
            let places = selected_places(v, &page);
            v.s.playlist_remove(&key, &places);
            v.views.selection = Default::default();
            ctx.request_repaint();
            return;
        }
    }
    match act {
        Some(Act::Play(i)) => {
            if now.as_ref() == ids.get(i) && here {
                v.s.toggle(v.player);
            } else {
                v.s.play_ids(v.player, &ids, i as isize, list_ctx());
            }
        }
        Some(Act::Choose(i, ctrl, shift)) => v.views.selection.choose(i, ctrl, shift),
        Some(Act::Menu(i, at)) => {
            if !v.views.selection.indices.contains(&i) {
                v.views.selection.choose(i, false, false);
            }
            let row = v.views.selection.indices.first().copied().unwrap_or(i);
            menus::track_menu(
                v.views.selection.ids(),
                at,
                Origin {
                    list: Some((
                        ids.clone(),
                        if v.views.selection.indices.len() > 1 {
                            row
                        } else {
                            i
                        },
                    )),
                    ctx: Some(list_ctx()),
                    playlist: Some((key.clone(), v.views.selection.clone())),
                },
            );
        }
        Some(Act::Like(id)) => v.s.toggle_like(&[id]),
        Some(Act::Go(route)) => v.go(route),
        Some(Act::Drag) => {
            page.drag = if filtered {
                vec![]
            } else {
                v.views.selection.indices.iter().copied().collect()
            };
        }
        None => {}
    }
    *PAGE.lock().unwrap() = Some(page);
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SuggestTab {
    Library,
    Discover,
    Saved,
}

pub(super) fn pill_btn(ui: &mut Ui, label: &str, active: bool, hi: Tint) -> egui::Response {
    let g = ui::labels::unwrapped(ui.painter(), label, font("HUD", 10.5), pal().text);
    let (rect, resp) = ui.allocate_exact_size(vec2(g.size().x + 22., 26.), Sense::click());
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    let hot = resp.hovered();
    let p = ui.painter();
    let fill = if active {
        hi.ink(0.14)
    } else if hot {
        Color32::from_white_alpha(14)
    } else {
        Color32::TRANSPARENT
    };
    let border = if active {
        hi.ink(0.55)
    } else if hot {
        pal().hair3
    } else {
        pal().hair2
    };
    p.rect(rect, 2, fill, (1., border), StrokeKind::Inside);
    p.galley(
        pos2(rect.center().x - g.size().x * 0.5, rect.center().y - g.size().y * 0.5),
        g,
        if active || hot { pal().text } else { pal().muted },
    );
    resp
}

fn show_suggestions(ui: &mut Ui, v: &mut View<'_>, key: &str, pl_name: &str, w: f32, hi: Tint) {
    use crate::integration::suggestions::DiscoverState;
    use string_extras::suggest::discover_track_key;

    let open_id = ui.scope_id().with(("suggest open", key));
    let tab_id = ui.scope_id().with(("suggest tab", key));
    let mut open: bool = ui.data(|d| d.get_temp(open_id)).unwrap_or(true);
    let mut tab: SuggestTab = ui
        .data(|d| d.get_temp(tab_id))
        .unwrap_or(SuggestTab::Library);
    if let Some(saved) = v.platform.suggestions.saved_demo {
        tab = if saved { SuggestTab::Saved } else { SuggestTab::Discover };
    }

    ui.painter()
        .hline(Rangef::new(ui.cursor().left(), ui.cursor().left() + w), ui.cursor().top(), (1., pal().hair2));
    ui.add_space(16.);

    // Header row: fold toggle + tabs + Refresh + Stop preview (when active).
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(8., 6.);
        let chevron = if open { "▾" } else { "▸" };
        let heading = ui
            .add(
                egui::Label::new(
                    hud(&format!("{chevron} SUGGESTED FOR THIS PLAYLIST"), 11.5)
                        .extra_letter_spacing(2.0)
                        .color(pal().secondary),
                )
                .selectable(false)
                .sense(Sense::click()),
            )
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        if heading.clicked() {
            open = !open;
        }
        if open {
            ui.add_space(8.);
            if pill_btn(ui, "IN YOUR LIBRARY", tab == SuggestTab::Library, hi).clicked() {
                tab = SuggestTab::Library;
            }
            if pill_btn(ui, "DISCOVER NEW", tab == SuggestTab::Discover, hi).clicked() {
                tab = SuggestTab::Discover;
            }
            let n = v.platform.suggestions.saved.items().len();
            let saved_label = if n == 0 { "SAVED FOR LATER".to_owned() } else { format!("SAVED FOR LATER  ·  {n}") };
            if pill_btn(ui, &saved_label, tab == SuggestTab::Saved, hi).clicked() {
                tab = SuggestTab::Saved;
            }
            if tab != SuggestTab::Saved && pill_btn(ui, "REFRESH", false, hi).clicked() {
                match tab {
                    SuggestTab::Saved => {}
                    SuggestTab::Library => v.platform.suggestions.refresh_library(key),
                    SuggestTab::Discover => {
                        if v.s.setting("discoverOnline").as_bool().unwrap_or(false) {
                            v.platform.suggestions.request_discover(
                                key,
                                v.s,
                                &v.platform.genres.store,
                                &v.platform.audio_brain.store,
                            );
                        }
                    }
                }
            }
            if v.s.previewing() && pill_btn(ui, "STOP PREVIEW", true, hi).clicked() {
                v.s.end_preview(v.player);
                v.platform.suggestions.clear_preview();
            }
        }
    });

    ui.data_mut(|d| {
        d.insert_temp(open_id, open);
        d.insert_temp(tab_id, tab);
    });
    if !open {
        return;
    }
    ui.add_space(12.);

    match tab {
        SuggestTab::Saved => super::saved::show(ui, v, Some((key, pl_name)), w, hi),
        SuggestTab::Library => {
            let mut active_preview = v
                .platform
                .suggestions
                .preview_key
                .clone()
                .filter(|_| v.s.previewing());
            let items = v.platform.suggestions.library_for(
                key,
                v.s,
                &v.platform.genres.store,
                &v.platform.audio_brain.store,
            );
            if items.is_empty() {
                let note = if v.platform.suggestions.library_loading() {
                    "Finding matches in your library…"
                } else if v.platform.audio_brain.store.is_empty() {
                    "No strong matches in your library yet. Turn on local sound analysis in Library → Genres & Sound for acoustic matching."
                } else {
                    "No more close matches in your library. Press Refresh to cycle back through strong picks."
                };
                ui.add(egui::Label::new(mono(note, 11.5).color(pal().faint)).wrap());
                return;
            }
            let mut add_id: Option<String> = None;
            let mut dismiss: Option<(String, String)> = None;
            let mut preview_song: Option<(String, f64)> = None;
            let mut stop_preview = false;
            let skip = ui::can_skip_rows(ui);
            for item in items {
                let Some(song) = v.s.models.by_id.get(&item.id) else {
                    continue;
                };
                let (row, _) = ui.allocate_exact_size(vec2(w, 50.), Sense::hover());
                // Keep the same geometry and cover preloading for a quick
                // jump to the end. Only the visible rows need text and buttons.
                let cy = row.center().y;
                let cover = area(row.left() + 8., cy - 18., 36., 36.);
                let image = v
                    .covers
                    .get_row(&song.cover, cover.width(), v.mono.then_some(hi));
                if skip && !ui.is_rect_visible(row.expand(2.)) {
                    continue;
                }
                let p = ui.painter().clone();
                if ui.rect_contains_pointer(row) {
                    p.rect_filled(row, 2, Color32::from_white_alpha(9));
                }
                ui::sleeve(&p, cover, image);
                let text_x = cover.right() + 12.;
                let actions_w = 186.;
                let room = (row.right() - text_x - actions_w).max(80.);
                ui::label(
                    &p,
                    area(text_x, row.top() + 7., room, 18.),
                    &song.title,
                    "Strong",
                    13.,
                    pal().text,
                );
                let sub = format!("{}  ·  {}", song.artist_name(), item.reason);
                ui::label(
                    &p,
                    area(text_x, row.top() + 26., room, 16.),
                    &sub,
                    "Mono",
                    11.,
                    pal().faint,
                );

                let play_r = area(row.right() - 172., cy - 13., 58., 26.);
                let is_this_preview = active_preview.as_deref() == Some(song.id.as_str());
                let play_btn = ui::hit(ui, play_r, ("slib-play", &song.id), "Preview song");
                p.rect(
                    play_r,
                    2,
                    if play_btn.hovered() || is_this_preview {
                        hi.ink(0.12)
                    } else {
                        Color32::TRANSPARENT
                    },
                    (1., pal().hair2),
                    StrokeKind::Inside,
                );
                ui::labels::anchored(
                    &p,
                    play_r.center(),
                    Align2::CENTER_CENTER,
                    if is_this_preview { "■ STOP" } else { "▶ TRY" },
                    font("HUD", 9.5),
                    if play_btn.hovered() || is_this_preview {
                        pal().text
                    } else {
                        pal().muted
                    },
                );
                if play_btn.clicked() {
                    if is_this_preview {
                        active_preview = None;
                        stop_preview = true;
                    } else {
                        preview_song = Some((song.id.as_str().to_owned(), song.duration * 0.3));
                    }
                }

                let add_r = area(row.right() - 106., cy - 13., 64., 26.);
                let add_btn = ui::hit(ui, add_r, ("slib-add", &song.id), "Add to playlist");
                p.rect(
                    add_r,
                    2,
                    if add_btn.hovered() {
                        hi.ink(0.18)
                    } else {
                        Color32::from_white_alpha(10)
                    },
                    (1., if add_btn.hovered() { hi.ink(0.6) } else { pal().hair2 }),
                    StrokeKind::Inside,
                );
                ui::labels::anchored(
                    &p,
                    add_r.center(),
                    Align2::CENTER_CENTER,
                    "+ ADD",
                    font("HUD", 10.),
                    if add_btn.hovered() { pal().text } else { pal().secondary },
                );
                if add_btn.clicked() {
                    add_id = Some(song.id.as_str().to_owned());
                }

                let dis_r = area(row.right() - 34., cy - 13., 26., 26.);
                let dis_btn = ui::hit(
                    ui,
                    dis_r,
                    ("slib-dis", &song.id),
                    "Dismiss (3 dismissals hide this artist)",
                );
                if dis_btn.hovered() {
                    p.rect(
                        dis_r,
                        2,
                        Color32::from_white_alpha(14),
                        (1., pal().hair2),
                        StrokeKind::Inside,
                    );
                }
                ui::labels::anchored(
                    &p,
                    dis_r.center(),
                    Align2::CENTER_CENTER,
                    "×",
                    font("Strong", 14.),
                    if dis_btn.hovered() { pal().text } else { pal().faint },
                );
                if dis_btn.clicked() {
                    dismiss = Some((song.id.as_str().to_owned(), song.artist.to_string()));
                }
            }
            if stop_preview {
                v.s.end_preview(v.player);
                v.platform.suggestions.clear_preview();
            }
            if let Some((id, from)) = preview_song {
                v.platform.suggestions.preview_key = Some(id.clone());
                let was_playing = v.st.playing;
                v.s.preview(v.player, &id, from, was_playing);
            }
            if let Some(id) = add_id {
                let added = !v.s.playlist_add(key, std::slice::from_ref(&id)).is_empty();
                v.platform.suggestions.accept_library(key, &id);
                v.views.toast.set(if added {format!("Added to {pl_name}")} else {format!("Already in {pl_name}")});
            }
            if let Some((id, artist)) = dismiss {
                v.platform.suggestions.dismiss_library(key, &id, &artist);
            }
        }
        SuggestTab::Discover => {
            let allowed = v.platform.suggestions.saved_demo.is_some() || v.s.setting("discoverOnline").as_bool().unwrap_or(false);
            if !allowed {
                ui.add(
                    egui::Label::new(
                        mono(
                            "Discover New sends song titles and artists to MusicBrainz, recording IDs to ListenBrainz, and titles and artists to Last.fm if Last.fm genres are enabled. Use Links to find a song in your browser.",
                            11.5,
                        )
                        .color(pal().muted),
                    )
                    .wrap(),
                );
                ui.add_space(8.);
                if pill_btn(ui, "ENABLE DISCOVER NEW", true, hi).clicked() {
                    v.s.set_setting("discoverOnline", true.into());
                    v.platform.suggestions.request_discover(
                        key,
                        v.s,
                        &v.platform.genres.store,
                        &v.platform.audio_brain.store,
                    );
                }
                return;
            }
            let state = v.platform.suggestions.discover_state(key).clone();
            if state == DiscoverState::Idle {
                v.platform.suggestions.request_discover(
                    key,
                    v.s,
                    &v.platform.genres.store,
                    &v.platform.audio_brain.store,
                );
                ui.label(
                    mono("Finding similar recordings…", 11.5)
                        .color(pal().faint),
                );
                return;
            }
            match state {
                DiscoverState::Idle | DiscoverState::Loading => {
                    ui.label(
                        mono("Finding similar recordings…", 11.5)
                            .color(pal().faint),
                    );
                }
                DiscoverState::Error(e) => {
                    ui.label(mono(&e, 11.5).color(pal().muted));
                }
                DiscoverState::Ready(items) if items.is_empty() => {
                    ui.add(
                        egui::Label::new(
                            mono(
                                "No close matches yet. Try another playlist or refresh later.",
                                11.5,
                            )
                            .color(pal().faint),
                        )
                        .wrap(),
                    );
                }
                DiscoverState::Ready(items) => {
                    let mut dismiss: Option<(String, String)> = None;
                    for item in &items {
                        let dkey = discover_track_key(&item.artist, &item.title);
                        let narrow = w < 445.;
                        let (row, _) = ui.allocate_exact_size(vec2(w, if narrow { 86. } else { 50. }), Sense::hover());
                        let p = ui.painter().clone();
                        if ui.rect_contains_pointer(row) {
                            p.rect_filled(row, 2, Color32::from_white_alpha(9));
                        }
                        let right = row.right() - 10.;
                        let cy = row.top() + 25.;
                        let text_x = row.left() + 10.;
                        let actions_w = if narrow { 12. } else { 234. };
                        let room = (right - text_x - actions_w).max(0.);
                        ui::label(
                            &p,
                            area(text_x, row.top() + 7., room, 18.),
                            &item.title,
                            "Strong",
                            13.,
                            pal().text,
                        );
                        let sub = format!("{}  ·  {}", item.artist, item.reason);
                        ui::label(
                            &p,
                            area(text_x, row.top() + 26., room, 16.),
                            &sub,
                            "Mono",
                            11.,
                            pal().faint,
                        );

                        let cy = if narrow { row.top() + 66. } else { cy };
                        super::saved::button(ui, v, area(right - 220., cy - 13., 108., 26.), item, &dkey, hi);
                        if let Some(link) = super::saved::links_menu(
                            ui,
                            area(right - 104., cy - 13., 64., 26.),
                            ("sdisc-links", &dkey),
                            &item.artist,
                            &item.title,
                            &item.link,
                            hi,
                            &mut v.views.toast,
                        ) {
                            crate::services::fire(ui.ctx(), move |s| s.open_link(&link));
                        }

                        let dis_r = area(right - 32., cy - 13., 26., 26.);
                        let dis_btn = ui::hit(
                            ui,
                            dis_r,
                            ("sdisc-dis", &dkey),
                            "Dismiss (3 dismissals hide this artist)",
                        );
                        if dis_btn.hovered() {
                            p.rect(
                                dis_r,
                                2,
                                Color32::from_white_alpha(14),
                                (1., pal().hair2),
                                StrokeKind::Inside,
                            );
                        }
                        ui::labels::anchored(
                            &p,
                            dis_r.center(),
                            Align2::CENTER_CENTER,
                            "×",
                            font("Strong", 14.),
                            if dis_btn.hovered() { pal().text } else { pal().faint },
                        );
                        if dis_btn.clicked() {
                            dismiss = Some((item.artist.clone(), item.title.clone()));
                        }
                    }
                    if let Some((artist, title)) = dismiss {
                        v.platform.suggestions.dismiss_discover(key, &artist, &title);
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use string_core::{library::Library, state::State};

    fn session() -> crate::playback::Session {
        let mut state = State::default();
        let path = "01 original.flac";
        state.fields.insert("liked".into(), json!({path: 12}));
        state.fields.insert("hidden".into(), json!({path: true}));
        state.fields.insert(
            "playlists".into(),
            json!([{"id":"p","name":"Mix","items":[path,"other.flac","gone.flac"]}]),
        );
        let library: Library = serde_json::from_value(json!({"v":1,"tracks":[
            {"path":path,"title":"First","genre":"Tango","albumArtist":"Guests"},
            {"path":"other.flac","title":"Second","genre":"Jazz"}
        ]}))
        .unwrap();
        crate::playback::Session::new(state, Default::default(), library)
    }

    #[test]
    fn saved_lists_display_hidden_songs_and_the_queue_skips_them() {
        let mut s = session();
        let rows = build(&s, "p", String::new());
        assert_eq!(rows.ids.as_ref(), &["01 original.flac", "other.flac"]);
        assert_eq!(s.models.liked.as_ref(), &["01 original.flac"]);
        assert_eq!(s.models.playlists[0].ids, rows.ids);
        assert!(Arc::ptr_eq(&s.models.playlists[0].ids, &rows.ids));
        assert!(
            s.state
                .queue
                .play_ids(&rows.ids, 0, json!({}), &s.models.catalog)
        );
        assert_eq!(s.state.queue.current(), Some("other.flac"));
        assert!(
            s.state
                .queue
                .insert(&s.models.liked, false, &s.models.catalog)
                .is_empty()
        );
    }

    #[test]
    fn a_playlists_columns_stand_where_the_song_tables_do() {
        // String's page at the size it opens at: the album, the date, the heart's middle and the end of the times.
        let c = cols(0., 1092.);
        assert_eq!(c.title.min, 66.);
        assert_eq!(c.album.unwrap().min, 482.);
        assert!((c.extra.unwrap().min - 763.28).abs() < 0.01);
        assert_eq!(c.like.center(), 953.);
        assert_eq!(c.dur.max, 1034.);
    }

    #[test]
    fn playlist_pages_keep_raw_places_and_dates_across_gaps_repeats_and_filters() {
        let mut s = session();
        let a = "01 original.flac";
        let b = "other.flac";
        s.set_field(
            "playlists",
            json!([{"id":"p","name":"Mix","items":[
                null, a, {"id":"missing"}, {"id":a,"at":23.5}, b,
                {"id":a,"at":41}, {"id":b,"at":65}, {"at":99}, {"id":a,"at":85}
            ]}]),
        );
        s.models.refresh_playlists(&s.state);
        let page = build(&s, "p", String::new());
        assert!(Arc::ptr_eq(&page.ids, &s.models.playlists[0].ids));
        assert_eq!((page.total, page.have), (7, 6));
        assert_eq!(page.ids.as_ref(), [a, a, b, a, b, a]);
        assert_eq!(page.places, [1, 3, 4, 5, 6, 8]);
        assert_eq!(page.added.as_ref(), [0, 23, 0, 41, 65, 85]);
        let shown = build(&s, "p", "Tango".into());
        assert_eq!((shown.total, shown.have), (7, 6));
        assert_eq!(shown.ids.as_ref(), [a, a, a, a]);
        assert_eq!(shown.places, [1, 3, 5, 8]);
        assert_eq!(shown.added.as_ref(), [0, 23, 41, 85]);
        let shown = build(&s, "p", "Jazz".into());
        assert_eq!(shown.ids.as_ref(), [b, b]);
        assert_eq!(shown.places, [4, 6]);
        s.playlist_remove("p", &[shown.places[1]]);
        let next = build(&s, "p", "Jazz".into());
        assert_ne!(page.revision, next.revision);
        assert_eq!(next.added.as_ref(), [0]);
        assert_eq!(next.places, [4]);
        assert!(build(&s, "p", "not here".into()).ids.is_empty());
    }

    #[test]
    fn playlist_filter_matches_genre_album_artist_and_filename_together() {
        let mut s = session();
        s.state.fields.remove("hidden");
        s.rebuild();
        let page = build(&s, "p", "gUeSTs original TANGO".into());
        assert_eq!(page.ids.as_ref(), &["01 original.flac"]);
        assert_eq!(page.places[0], 0);
    }
}
