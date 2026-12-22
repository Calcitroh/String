use super::*;
use crate::{
    model::{Ids, Models},
    ui::covers::CoverCache,
};
use string_core::queue::SongId;
use std::{
    cell::RefCell,
    collections::{BTreeSet, HashMap},
    sync::{Arc, Weak},
};
#[derive(Clone)]
struct ExportedRows {
    ids: Weak<[SongId]>,
    indices: Vec<usize>,
}
#[derive(Default, Clone)]
pub struct Selection {
    pub indices: BTreeSet<usize>,
    // Indices always belong to this immutable list. A playlist row also has an added time.
    rows: Option<Ids>,
    added: Option<Arc<[i64]>>,
    // Both song tables and playlists export Ids. Track the exact occurrences while
    // the payload is held, including their original order across a sort.
    exported: RefCell<Option<ExportedRows>>,
    anchor: Option<usize>,
    pub(crate) shown: bool,
    pub reveal: Option<usize>,
}
impl Selection {
    pub fn display(&mut self, ids: &Ids, added: Option<&Arc<[i64]>>) {
        if let Some(old) = &self.rows
            && !Arc::ptr_eq(old, ids)
        {
            super::menus::list_replaced(old, Some(ids));
        }
        self.bind(ids, added);
    }

    pub fn left_list(&mut self) {
        if let Some(old) = &self.rows {
            super::menus::list_replaced(old, None);
        }
        *self = Self::default();
    }

    pub fn bind(&mut self, ids: &Ids, added: Option<&Arc<[i64]>>) {
        self.shown = true;
        if self.rows.as_ref().is_some_and(|old| Arc::ptr_eq(old, ids))
            && match (&self.added, added) {
                (None, None) => true,
                (Some(a), Some(b)) => Arc::ptr_eq(a, b),
                _ => false,
            }
        {
            return;
        }
        if let Some(old) = &self.rows {
            let exported = self.exported.get_mut();
            if exported.as_ref().is_some_and(|e| e.ids.strong_count() == 0) {
                *exported = None;
            }
            if !self.indices.is_empty() || self.anchor.is_some() || exported.is_some() {
                // For legacy entries without a timestamp, distinguish equal occurrences by their
                // order. If their count changed, there is no way to identify the surviving one.
                let old_added = self.added.as_deref();
                let key = |i: usize| (old[i].as_str(), old_added.map(|at| at[i]));
                let mut positions: HashMap<_, (Vec<usize>, Vec<usize>)> = self
                    .indices
                    .iter()
                    .copied()
                    .chain(self.anchor)
                    .chain(exported.iter().flat_map(|e| e.indices.iter().copied()))
                    .filter(|&i| i < old.len())
                    .map(|i| (key(i), Default::default()))
                    .collect();
                for i in 0..old.len() {
                    if let Some((before, _)) = positions.get_mut(&key(i)) {
                        before.push(i);
                    }
                }
                for (i, id) in ids.iter().enumerate() {
                    if let Some((_, after)) =
                        positions.get_mut(&(id.as_str(), added.map(|at| at[i])))
                    {
                        after.push(i);
                    }
                }
                let remap = |i: usize| {
                    if i >= old.len() {
                        return None;
                    }
                    let (before, after) = positions.get(&key(i))?;
                    if before.len() != after.len() {
                        return None;
                    }
                    Some(after[before.binary_search(&i).ok()?])
                };
                self.indices = self.indices.iter().copied().filter_map(remap).collect();
                self.anchor = self.anchor.and_then(remap);
                if let Some(e) = exported {
                    e.indices = e.indices.iter().copied().filter_map(remap).collect();
                }
            }
            self.reveal = None;
        } else {
            self.indices.retain(|&i| i < ids.len());
            self.anchor = self.anchor.filter(|&i| i < ids.len());
        }
        self.rows = Some(ids.clone());
        self.added = added.cloned();
    }

    /// Resolve a menu opened before playlist edits against the current raw playlist places.
    pub fn playlist_places(&mut self, entries: &[(usize, String, i64)]) -> Vec<usize> {
        let ids = entries
            .iter()
            .map(|(_, id, _)| SongId::from(id.as_str()))
            .collect();
        let added = entries.iter().map(|(_, _, at)| *at).collect();
        self.bind(&ids, Some(&added));
        self.indices.iter().map(|&i| entries[i].0).collect()
    }

    pub fn choose(&mut self, i: usize, ctrl: bool, shift: bool) {
        if shift {
            let a = self.anchor.unwrap_or(i);
            if !ctrl {
                self.indices.clear()
            }
            self.indices.extend(a.min(i)..=a.max(i));
        } else if ctrl {
            if !self.indices.remove(&i) {
                self.indices.insert(i);
            }
            self.anchor = Some(i);
        } else {
            self.indices.clear();
            self.indices.insert(i);
            self.anchor = Some(i);
        }
    }
    pub fn ids(&self) -> Ids {
        let ids = self.rows.as_deref().unwrap_or_default();
        let selected: Ids = self
            .indices
            .iter()
            .filter_map(|&i| ids.get(i))
            .cloned()
            .collect();
        *self.exported.borrow_mut() = Some(ExportedRows {
            ids: Arc::downgrade(&selected),
            indices: self
                .indices
                .iter()
                .copied()
                .filter(|&i| i < ids.len())
                .collect(),
        });
        selected
    }
    pub(super) fn dragged_ids(&self, payload: &Ids) -> Option<Vec<SongId>> {
        let exported = self.exported.borrow();
        let e = exported.as_ref()?;
        if !e.ids.ptr_eq(&Arc::downgrade(payload)) {
            return None;
        }
        let rows = self.rows.as_ref()?;
        Some(
            e.indices
                .iter()
                .filter(|i| self.indices.contains(i))
                .map(|&i| rows[i].clone())
                .collect(),
        )
    }
}
#[derive(Debug, Clone, Copy)]
pub enum Action {
    Play(usize),
    PlayNext,
    Append,
    Like,
    Sort(&'static str),
    LikeOne(usize),
    Toggle,
    Album(usize),
    Artist(usize),
    /// Right-click on this row: the caller opens the song menu here.
    Menu(usize, egui::Pos2),
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Columns {
    Added,
    Album,
    Plain,
    Liked,
    Popular,
}
pub struct Table<'a> {
    pub ids: &'a Ids,
    pub models: &'a Models,
    pub columns: Columns,
    pub liked: &'a serde_json::Value,
    pub plays: &'a serde_json::Value,
    pub now: Option<&'a str>,
    pub playing: bool,
    pub tint: Tint,
    pub mono: bool,
    pub playlist: bool,
    pub sort: Option<(&'a str, bool)>,
}

fn row_link(
    ui: &mut Ui,
    r: Rect,
    text: &str,
    size: f32,
    id: (&str, usize),
    interactive: bool,
    tint: Tint,
) -> bool {
    let Some((at, galley)) = place(
        ui.painter(),
        r,
        text,
        "UI",
        size,
        0.,
        Color32::PLACEHOLDER,
        Align2::LEFT_CENTER,
    ) else {
        return false;
    };
    let hit_rect = r.with_max_x(at.right().min(r.right()));
    let response = interactive.then(|| hit(ui, hit_rect, id, text));
    let hovered = response.as_ref().is_some_and(Response::hovered);
    let p = ui.painter();
    if hovered
        && let Some(row) = galley.rows.first()
        && let Some(glyph) = row.glyphs.first()
    {
        let baseline = at.top() + row.pos.y + glyph.pos.y;
        p.hline(hit_rect.x_range(), baseline + 3., (1., tint.ink(0.5)));
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    paint_placed(
        p,
        r,
        0.,
        at,
        galley,
        if hovered { pal().text } else { pal().muted },
    );
    response.is_some_and(|r| r.clicked())
}

/// Where a wide song table's album, date and heart columns begin, from its left edge. A playlist's own table takes
/// them from here too, so every list of songs lines up.
pub fn columns_at(w: f32) -> [f32; 3] {
    let like = w - 154.;
    [
        66. + (w - 260.).max(180.) * 0.50,
        like - (w * 0.16).max(88.),
        like,
    ]
}

/// Drag payloads use Ids. A right-click returns `Action::Menu`; the caller opens `ui::menus::track_menu`.
pub fn show(
    ui: &mut Ui,
    table: Table<'_>,
    selection: &mut Selection,
    covers: &mut CoverCache,
) -> Option<Action> {
    let Table {
        ids,
        models,
        columns,
        liked,
        plays,
        now,
        playing,
        tint,
        mono,
        playlist,
        sort,
    } = table;
    selection.display(ids, None);
    let mut action = None;
    let w = ui.available_width();
    let compact = w < 670.;
    let album = !compact && columns != Columns::Album;
    let extra = !compact && matches!(columns, Columns::Liked | Columns::Added | Columns::Popular);
    let [album_x, date_x, like_x] = columns_at(w);
    let title_end = if album { album_x } else { like_x };
    let extra_x = if extra { date_x } else { like_x };
    let cols = [12., 66., title_end, extra_x, w - 104., w - 58.];
    let (_, header) = ui.allocate_space(vec2(w, 36.));
    let base = header.left();
    let extra_title = match columns {
        Columns::Popular => "PLAYS",
        Columns::Liked => "LIKED",
        _ => "ADDED",
    };
    for (a, b, title, k) in [
        (0, 1, "#", ""),
        (1, 2, "TITLE", "title"),
        (2, 3, "ALBUM", "album"),
        (3, 4, extra_title, "added"),
        (4, 5, "TIME", "duration"),
    ] {
        if (a == 2 && !album) || (a == 3 && !extra) {
            continue;
        }
        let mut r = area(base + cols[a], header.top(), cols[b] - cols[a], 36.);
        if a == 0 {
            r = r.with_min_x(base + 28.);
        }
        let sorted;
        let caption = if let Some((key, ascending)) = sort
            && key == k
        {
            sorted = format!("{title} {}", if ascending { "▴" } else { "▾" });
            sorted.as_str()
        } else {
            title
        };
        super::spaced(
            ui.painter(),
            r,
            caption,
            "Mono",
            10.,
            0.,
            if sort.is_some_and(|(key, _)| key == k) {
                pal().text
            } else {
                pal().muted
            },
            // The times end at the column's right edge, so their heading does too.
            if a == 4 {
                Align2::RIGHT_CENTER
            } else {
                Align2::LEFT_CENTER
            },
        );
        if sort.is_some() && !k.is_empty() && hit(ui, r, ("sort", k), title).clicked() {
            action = Some(Action::Sort(k));
        }
    }
    ui.painter()
        .hline(header.x_range(), header.bottom(), (1., pal().hair2));
    ui.spacing_mut().item_spacing.y = 0.;
    if ids.is_empty() {
        return action;
    }
    use super::row_dates::Detail;
    let reveal = selection.reveal.take();
    // Keep one entrance per table. Scrolling and sorting don't restart individual rows.
    let wave = library_motion::Motion::current(ui.ctx())
        .wave(ui.ctx(), ui.scope_id().with("tracks entrance"));
    let mut paint_rows = |ui: &mut Ui, range: std::ops::Range<usize>| {
        let opacity = ui.opacity();
        let mut text = labels::RowText::default();
        for (visible, i) in range.enumerate() {
            let Some(song) = models.by_id.get(&ids[i]) else {
                continue;
            };
            let (r, response) = ui.allocate_exact_size(vec2(w, ROW), Sense::click_and_drag());
            ui.set_opacity(opacity * (0.55 + 0.45 * wave.at(visible, 12)));
            let p = ui.painter();
            let active = now == Some(song.id.as_str());
            let selected = selection.indices.contains(&i);
            response.widget_info(|| {
                WidgetInfo::selected(
                    Role::ListBoxOption,
                    true,
                    selected,
                    format!("{} · {}", song.title, song.artist_name()),
                )
            });
            let over = ui.rect_contains_pointer(r);
            let light = feedback(&response, over);
            if selected || light > 0. || active {
                p.rect_filled(
                    r,
                    0,
                    tint.ink(if selected {
                        0.105
                    } else if active {
                        0.06
                    } else {
                        0.045 * light
                    }),
                );
            }
            if playlist {
                p.hline(r.x_range(), r.bottom() - 0.5, (1., pal().hair));
            }
            let line =
                |a: usize, b: usize| area(r.left() + cols[a], r.top(), cols[b] - cols[a] - 6., ROW);
            let num = area(r.left() + 10., r.top(), 44., ROW);
            if over {
                let res = hit(ui, num, ("play row", i), "Play or pause song");
                glyph::draw(
                    ui.painter(),
                    Rect::from_center_size(num.center(), Vec2::splat(17.)),
                    if active && playing { "pausef" } else { "playf" },
                    pal().text,
                );
                if res.clicked() {
                    action = Some(if active {
                        Action::Toggle
                    } else {
                        Action::Play(i)
                    });
                }
            } else if active {
                glyph::draw(
                    ui.painter(),
                    Rect::from_center_size(num.center(), Vec2::splat(15.)),
                    if playing { "pulse" } else { "pause" },
                    tint.ink(1.),
                );
            } else {
                let n = if columns == Columns::Album && song.number > 0 {
                    song.number as usize
                } else {
                    i + 1
                };
                labels::anchored(
                    ui.painter(),
                    num.center(),
                    Align2::CENTER_CENTER,
                    text.number(n),
                    font("Mono", 11.),
                    pal().faint,
                );
            }
            let p = ui.painter().clone();
            let cover = area(r.left() + cols[1], r.center().y - 19., 38., 38.);
            sleeve(
                &p,
                cover,
                covers.get_row(&song.cover, cover.width(), mono.then_some(tint)),
            );
            let x = cover.right() + 12.;
            let end = r.left() + cols[2] - 8.;
            label(
                &p,
                area(x, r.top() + 6., end - x, 21.),
                &song.title,
                "Strong",
                14.,
                pal().text,
            );
            if row_link(
                ui,
                area(x, r.top() + 27., end - x, 18.),
                song.artist_name(),
                12.,
                ("row artist", i),
                over && !song.artist_key.is_empty(),
                tint,
            ) {
                action = Some(Action::Artist(i));
            }
            if album
                && row_link(
                    ui,
                    line(2, 3),
                    &song.album,
                    13.,
                    ("row album", i),
                    over && !song.album_key.is_empty(),
                    tint,
                )
            {
                action = Some(Action::Album(i));
            }
            if extra {
                let value = match columns {
                    Columns::Liked => Detail::Song(liked[song.id.as_str()].as_i64().unwrap_or(0)),
                    Columns::Popular => Detail::Plays(plays[song.id.as_str()][0].as_u64()),
                    _ => Detail::Song(song.added),
                }
                .text(i);
                label(
                    &p,
                    area(r.left() + extra_x, r.top(), like_x - extra_x, ROW),
                    &value,
                    "Mono",
                    11.,
                    super::row_dates::ink(pal()),
                );
            }
            let is_liked =
                !liked[song.id.as_str()].is_null() && liked[song.id.as_str()] != false && liked[song.id.as_str()] != 0;
            if over || is_liked {
                let hr = area(r.left() + like_x, r.center().y - 15., 30., 30.);
                let icon = Rect::from_center_size(hr.center(), Vec2::splat(13.));
                if is_liked {
                    crate::screens::cards::lit_heart(&p, icon, tint);
                } else {
                    glyph::draw(&p, icon, "heart", pal().muted);
                }
                if hit(ui, hr, ("row like", i), "Toggle liked").clicked() {
                    action = Some(Action::LikeOne(i));
                }
            }
            labels::anchored(
                &p,
                pos2(r.right() - 58., r.center().y),
                Align2::RIGHT_CENTER,
                text.duration(song.duration),
                font("Mono", 12.),
                pal().muted,
            );
            if response.clicked() {
                let m = ui.input(|s| s.modifiers);
                selection.choose(i, m.ctrl, m.shift);
            }
            if (response.secondary_clicked() || response.drag_started())
                && !selection.indices.contains(&i)
            {
                selection.choose(i, false, false);
            }
            if response.drag_started() {
                response.dnd_set_drag_payload(selection.ids());
            }
            if response.double_clicked() {
                action = Some(Action::Play(i));
            }
            if let Some(at) = crate::ui::menus::menu_pos(&response) {
                action = Some(Action::Menu(i, at));
            }
        }
        ui.set_opacity(opacity);
    };
    if columns == Columns::Added {
        let mut scroll = egui::ScrollArea::vertical().auto_shrink([false, false]);
        if let Some(i) = reveal {
            scroll = scroll.vertical_scroll_offset(i.saturating_sub(2) as f32 * ROW);
        }
        scroll.show_rows(ui, ROW, ids.len(), paint_rows);
    } else {
        let rect = ui.allocate_space(vec2(w, ids.len() as f32 * ROW)).1;
        let visible = rect.intersect(ui.clip_rect());
        if visible.is_positive() {
            let start = ((visible.top() - rect.top()) / ROW).floor() as usize;
            let end = (((visible.bottom() - rect.top()) / ROW).ceil() as usize).min(ids.len());
            let mut rows = child(
                ui,
                area(
                    rect.left(),
                    rect.top() + start as f32 * ROW,
                    w,
                    (end - start) as f32 * ROW,
                ),
                "tracks",
            );
            rows.skip_ahead_auto_ids(start);
            paint_rows(&mut rows, start..end);
        }
    }
    action
}

#[cfg(test)]
mod selection_tests {
    use super::*;
    use crate::playback::Session;
    fn ids(names: &[&str]) -> Ids {
        names.iter().map(|s| (*s).into()).collect()
    }

    #[test]
    fn row_links_hit_only_the_displayed_text() {
        let ctx = Context::default();
        let mut fonts = egui::FontDefinitions::default();
        fonts.families.insert(
            egui::FontFamily::Name("UI".into()),
            fonts.families[&egui::FontFamily::Proportional].clone(),
        );
        ctx.set_fonts(fonts);
        for (key, text, size, width) in [
            ("row artist", "iii", 12., 160.),
            ("row album", "WWWWWWWWWW", 13., 35.),
        ] {
            let r = area(20., 20., width, 18.);
            let draw = |x: f32| {
                let pos = pos2(x, r.center().y);
                let mut bounds = Rect::NOTHING;
                let out = ctx.run_ui(
                    egui::RawInput {
                        events: vec![egui::Event::PointerMoved(pos)],
                        ..Default::default()
                    },
                    |ui| {
                        row_link(ui, r, text, size, (key, 0), true, Tint::Mono);
                        bounds = ctx
                            .read_response(ui.scope_id().with((key, 0_usize)))
                            .unwrap()
                            .rect;
                    },
                );
                let cursor = out.platform_output.cursor_icon;
                out.drop_without_applying_deltas();
                (bounds, cursor)
            };
            let (bounds, _) = draw(r.left());
            assert!(bounds.width() > 0. && bounds.right() <= r.right());
            if key == "row artist" {
                assert!(bounds.width() < 15.);
            }
            assert_eq!(draw(bounds.center().x).1, egui::CursorIcon::PointingHand);
            assert_ne!(draw(bounds.right() + 10.).1, egui::CursorIcon::PointingHand);
        }
    }

    #[test]
    fn the_time_heading_ends_where_the_times_do() {
        let ctx = Context::default();
        crate::theme::install(&ctx);
        let mut library = string_core::library::Library::default();
        let mut song = string_core::library::Track {
            path: "a.flac".into(),
            ..Default::default()
        };
        song.tags.duration = 24.;
        library.tracks.push(song);
        let s = Session::new(Default::default(), Default::default(), library);
        let none = serde_json::Value::Null;
        for sort in [None, Some(("duration", true))] {
            let output = ctx.run_ui(Default::default(), |ui| {
                ui.set_width(1092.);
                let table = Table {
                    ids: &s.models.songs,
                    models: &s.models,
                    columns: Columns::Added,
                    liked: &none,
                    plays: &none,
                    now: None,
                    playing: false,
                    tint: Tint::Mono,
                    mono: false,
                    playlist: false,
                    sort,
                };
                show(ui, table, &mut Selection::default(), &mut CoverCache::new(&ctx));
            });
            let end = |start: &str| {
                output
                    .shapes
                    .iter()
                    .find_map(|shape| match &shape.shape {
                        egui::Shape::Text(t) if t.galley.text().starts_with(start) => {
                            assert!(!t.galley.elided, "{start} is cut short");
                            Some(t.pos.x + t.galley.size().x)
                        }
                        _ => None,
                    })
                    .expect(start)
            };
            assert!(
                (end("TIME") - end("0:24")).abs() <= 1.,
                "TIME ends at {}, the times at {}",
                end("TIME"),
                end("0:24")
            );
            output.drop_without_applying_deltas();
        }
    }

    #[test]
    fn drag_keeps_source_order_and_cannot_adopt_a_replacement_occurrence() {
        let mut source = Selection::default();
        source.bind(&ids(&["x", "b", "a", "x"]), Some(&[1, 2, 3, 4].into()));
        source.choose(0, false, false);
        source.choose(1, true, false);
        source.choose(2, true, false);
        let payload = source.ids();
        let mut other = source.clone();
        other.left_list();
        other.bind(&payload, None);
        assert!(other.dragged_ids(&payload).is_none());
        source.bind(&ids(&["a", "x", "b"]), Some(&[3, 4, 2].into()));
        source.indices.insert(1);
        assert_eq!(source.dragged_ids(&payload).unwrap(), ["b", "a"]);
    }

    #[test]
    fn audit_selection_plays_and_adds_only_the_surviving_song() {
        let mut selection = Selection::default();
        selection.bind(&ids(&["a", "b", "c", "d"]), None);
        selection.choose(1, false, false);
        selection.choose(3, true, false);
        let visible = ids(&["c", "a", "b"]);
        selection.bind(&visible, None);
        let mut library = string_core::library::Library::default();
        library.tracks = visible
            .iter()
            .map(|id| string_core::library::Track {
                path: id.as_str().into(),
                ..Default::default()
            })
            .collect();
        let mut s = Session::new(Default::default(), Default::default(), library);
        let key = s.new_playlist("Mix", &[]);
        s.playlist_add(&key, &selection.ids());
        assert_eq!(s.playlist_entries(&key)[0].1, "b");
        assert_eq!(selection.indices.len(), 1);
        let start = *selection.indices.first().unwrap() as isize;
        assert!(s.state.play_ids(
            &visible,
            start,
            serde_json::json!({"kind":"songs"}),
            &s.models.catalog,
            1
        ));
        assert_eq!(s.state.queue.current(), Some("b"));
        selection.bind(&ids(&[]), None);
        selection.bind(&visible, None);
        assert!(selection.indices.is_empty());
    }
    #[test]
    fn audit_delete_removes_only_the_chosen_playlist_occurrence() {
        let mut selection = Selection::default();
        let before = ids(&["a", "a", "b"]);
        selection.bind(&before, Some(&[101, 102, 103].into()));
        selection.choose(1, false, false);
        let after = ids(&["b", "a", "a"]);
        selection.bind(&after, Some(&[103, 101, 102].into()));
        let mut s = Session::new(Default::default(), Default::default(), Default::default());
        s.set_field("playlists", serde_json::json!([{"id":"p","items":[{"id":"b","at":103},{"id":"a","at":101},{"id":"a","at":102}]}]));
        s.playlist_remove("p", &selection.indices.iter().copied().collect::<Vec<_>>());
        assert_eq!(
            s.playlist_entries("p"),
            vec![(0, "b".into(), 103), (1, "a".into(), 101)]
        );
    }
    #[test]
    fn same_ids_with_new_dates_still_move_the_selected_occurrence() {
        let rows = ids(&["a", "a", "b"]);
        let dates = [23, 77, 89].into();
        let mut picked = Selection::default();
        picked.bind(&rows, Some(&dates));
        assert!(Arc::ptr_eq(picked.added.as_ref().unwrap(), &dates));
        picked.choose(1, false, false);
        picked.bind(&rows, Some(&[77, 23, 89].into()));
        assert_eq!(picked.indices, [0].into());
        picked.bind(&rows, Some(&[99, 23, 89].into()));
        assert!(picked.indices.is_empty());
    }

    #[test]
    fn open_menu_resolves_current_raw_places_and_drops_ambiguous_legacy_rows() {
        let mut picked = Selection::default();
        picked.bind(&ids(&["a", "a", "b", "b"]), Some(&[0, 0, 80, 90].into()));
        picked.choose(1, false, false);
        picked.choose(3, true, false);
        let current = [(0, "a".into(), 0), (2, "b".into(), 90), (3, "b".into(), 80)];
        assert_eq!(picked.playlist_places(&current), [2]);
        assert_eq!(picked.ids().as_ref(), ["b"]);
    }
}
