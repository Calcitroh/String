mod chart;
pub(crate) mod smoke;
mod spotify_panel;
#[cfg(test)]
mod spotify_tests;

use crate::{
    model::{CoverSource, norm},
    playback::Session,
    route::Route,
    theme::*,
    ui::{self, area, library_motion::Motion},
    view::View,
};
use chrono::{Datelike, Local, Weekday};
use egui::{Align2, CornerRadius, StrokeKind, Ui, pos2, vec2};
use std::{
    sync::Arc,
    time::{Duration, Instant},
};
use string_core::stats::{Listening, PeriodKind, PeriodKind::*, Unit};
use windows::{
    Win32::Globalization::{
        GetUserPreferredUILanguages, MUI_LANGUAGE_NAME, U_ZERO_ERROR, ULOC_FULLNAME_CAPACITY,
        uloc_addLikelySubtags,
    },
    core::{PCSTR, PWSTR},
};

const KINDS: [(PeriodKind, &str, &str, &str); 5] = [
    (Day, "day", "Today", "Yesterday"),
    (Week, "week", "This week", "Last week"),
    (Month, "month", "This month", "Last month"),
    (Year, "year", "This year", "Last year"),
    (All, "all", "All time", ""),
];
const REFRESH: Duration = Duration::from_secs(20);
/// Rows in Top artists and Top songs, and with Expand.
const TOP: usize = 10;
const TOP_EXPANDED: usize = 50;

fn duration(seconds: f64, short: bool) -> String {
    let seconds = seconds.round() as u64;
    if seconds < 60 {
        return match (seconds > 0, short) {
            (true, true) => "<1m",
            (true, false) => "< 1 min",
            (false, true) => "0m",
            _ => "0 min",
        }
        .into();
    }
    let (h, m) = (seconds / 3600, seconds % 3600 / 60);
    let (hours, mins) = if short { ("h", "m") } else { (" hr", " min") };
    match (h, m) {
        (0, _) => format!("{m}{mins}"),
        (_, 0) => format!("{h}{hours}"),
        _ => format!("{h}{hours} {m}{mins}"),
    }
}

fn week_start() -> Weekday {
    let (mut count, mut size) = (0, 0);
    let language = unsafe {
        GetUserPreferredUILanguages(MUI_LANGUAGE_NAME, &mut count, None, &mut size)
            .ok()
            .and_then(|()| {
                let mut names = vec![0; size as usize];
                GetUserPreferredUILanguages(
                    MUI_LANGUAGE_NAME,
                    &mut count,
                    Some(PWSTR(names.as_mut_ptr())),
                    &mut size,
                )
                .ok()?;
                let first = names.split(|&c| c == 0).next().filter(|s| !s.is_empty())?;
                String::from_utf16(first).ok()
            })
    };
    week_start_for_language(language.as_deref().unwrap_or("en-US"))
}

// The web view uses CLDR week data. Windows ICU supplies the likely territory for a
// language-only tag and decodes Unicode locale extensions, but its week table can be older.
fn week_start_for_language(language: &str) -> Weekday {
    let Ok(input) = std::ffi::CString::new(language) else {
        return Weekday::Mon;
    };
    let mut status = U_ZERO_ERROR;
    let mut output = [0u8; ULOC_FULLNAME_CAPACITY as usize];
    let len = unsafe {
        uloc_addLikelySubtags(
            PCSTR(input.as_ptr().cast()),
            PCSTR(output.as_mut_ptr()),
            output.len() as i32,
            &mut status,
        )
    };
    if status.0 > 0 || len < 0 || len as usize >= output.len() {
        return Weekday::Mon;
    }
    let Ok(locale) = std::str::from_utf8(&output[..len as usize]) else {
        return Weekday::Mon;
    };
    let (base, keywords) = locale.split_once('@').unwrap_or((locale, ""));
    let keyword = |name: &str| {
        keywords
            .split(';')
            .filter_map(|s| s.split_once('='))
            .find(|(k, _)| *k == name)
            .map(|(_, v)| v)
    };
    if let Some(first) = keyword("fw")
        .filter(|s| s.len() == 3)
        .and_then(|s| s.parse::<Weekday>().ok())
    {
        return first;
    }
    if keyword("calendar") == Some("iso8601") {
        return Weekday::Mon;
    }

    let is_region = |s: &str| {
        (s.len() == 2 && s.bytes().all(|c| c.is_ascii_alphabetic()))
            || (s.len() == 3 && s.bytes().all(|c| c.is_ascii_digit()))
    };
    let region = keyword("rg")
        .and_then(|s| s.strip_suffix("zzzz"))
        .filter(|s| is_region(s))
        .or_else(|| {
            language
                .split('-')
                .skip(1)
                .take_while(|s| s.len() > 1)
                .find(|s| is_region(s))
        })
        .or_else(|| {
            base.rsplit_once('_')
                .map(|(_, region)| region)
                .filter(|s| is_region(s))
        })
        // Older Windows ICU leaves its Quechua name (quz) unexpanded. CLDR maps quz to qu-Latn-PE.
        .unwrap_or(if base.split('_').next() == Some("quz") {
            "PE"
        } else {
            "001"
        });
    // Non-Monday territories (including aliases), generated with Intl.Locale weekInfo,
    // ICU 78.2 / CLDR 48, for und-AA through und-ZZ and und-000 through und-999.
    match region.to_ascii_uppercase().as_str() {
        "MV" | "462" => Weekday::Fri,
        "AF" | "BH" | "DJ" | "DZ" | "EG" | "IQ" | "IR" | "JO" | "KW" | "LY" | "OM" | "QA"
        | "SD" | "SY" | "004" | "012" | "048" | "262" | "364" | "368" | "400" | "414" | "434"
        | "512" | "634" | "729" | "736" | "760" | "818" => Weekday::Sat,
        "AG" | "AS" | "BD" | "BR" | "BS" | "BT" | "BU" | "BW" | "BZ" | "CA" | "CO" | "DM"
        | "DO" | "ET" | "GT" | "GU" | "HK" | "HN" | "ID" | "IL" | "IN" | "IS" | "JM" | "JP"
        | "JT" | "KE" | "KH" | "KR" | "LA" | "MH" | "MI" | "MM" | "MO" | "MT" | "MX" | "MZ"
        | "NI" | "NP" | "NT" | "PA" | "PE" | "PH" | "PK" | "PR" | "PT" | "PU" | "PY" | "PZ"
        | "RH" | "SA" | "SG" | "SV" | "TH" | "TT" | "TW" | "UM" | "US" | "VE" | "VI" | "WK"
        | "WS" | "YD" | "YE" | "ZA" | "ZW" | "016" | "028" | "044" | "050" | "064" | "072"
        | "076" | "084" | "104" | "116" | "124" | "158" | "170" | "212" | "214" | "222" | "230"
        | "231" | "316" | "320" | "340" | "344" | "352" | "356" | "360" | "376" | "388" | "392"
        | "404" | "410" | "418" | "446" | "470" | "484" | "508" | "524" | "536" | "558" | "581"
        | "584" | "586" | "591" | "600" | "604" | "608" | "620" | "630" | "682" | "702" | "710"
        | "716" | "720" | "764" | "780" | "840" | "850" | "862" | "882" | "886" | "887" => {
            Weekday::Sun
        }
        _ => Weekday::Mon,
    }
}
struct Bucket {
    label: String,
    long: String,
    seconds: f64,
}
fn bucket(kind: PeriodKind, unit: &Unit, i: usize, seconds: f64) -> Bucket {
    let date = unit.from;
    let fmt = |s| date.format(s).to_string();
    let (label, long) = match kind {
        Day => {
            let h = unit.hour.unwrap_or_default();
            let hour = (h + 11) % 12 + 1;
            let half = if h < 12 { "AM" } else { "PM" };
            let label = if h.is_multiple_of(6) {
                format!("{hour}{}", if h < 12 { 'a' } else { 'p' })
            } else {
                String::new()
            };
            (label, format!("{hour} {half}"))
        }
        Week => (fmt("%a"), fmt("%A, %b %-d")),
        Month => (
            if i == 0 || date.day().is_multiple_of(5) {
                date.day().to_string()
            } else {
                String::new()
            },
            fmt("%a, %b %-d"),
        ),
        Year | All => (
            if kind == All && (i == 0 || date.month() == 1) {
                fmt("%b '%y")
            } else {
                fmt("%b").chars().take(1).collect()
            },
            fmt("%B %Y"),
        ),
    };
    Bucket {
        label,
        long,
        seconds,
    }
}
struct Rank {
    title: String,
    artist: Option<String>,
    seconds: f64,
    cover: Arc<CoverSource>,
    key: Option<String>,
    /// Said on hover when a song can't be played from here.
    missing: &'static str,
}
struct Snapshot {
    drawn: Instant,
    kind: PeriodKind,
    spotify_revision: u64,
    subtitle: String,
    has_history: bool,
    tiles: Vec<(String, String)>,
    chart_title: &'static str,
    note: String,
    buckets: Vec<Bucket>,
    current: Option<usize>,
    artists: Vec<Rank>,
    tracks: Vec<Rank>,
    phone: PhoneSummary,
}
fn fallback_art(seed: String) -> Arc<CoverSource> {
    Arc::new(CoverSource {
        seed: seed.into(),
        ..Default::default()
    })
}
fn total(model: &Listening, from: chrono::NaiveDate, to: chrono::NaiveDate) -> f64 {
    // All time starts after today when the first plays were recorded with the PC's clock ahead.
    if from > to {
        return 0.;
    }
    model.days().range(from..=to).map(|(_, d)| d.s).sum()
}
/// Pure chart and ranking data, with no references to the UI or session.
struct Calculated {
    kind: PeriodKind,
    subtitle: String,
    has_history: bool,
    tiles: Vec<(String, String)>,
    note: String,
    buckets: Vec<Bucket>,
    current: Option<usize>,
    range: string_core::stats::Range,
}

impl Calculated {
    fn read(model: &Listening, kind: PeriodKind) -> Self {
        let now = Local::now().naive_local();
        let week = week_start();
        let period = |k| model.period(k, now, week).expect("current calendar period");
        let first = model.first_day();
        let since = |day: chrono::NaiveDate| format!("Since {}", day.format("%b %-d, %Y"));
        let tiles = KINDS
            .iter()
            .map(|&(k, _, _, prev)| {
                let p = period(k);
                let below = match p.previous {
                    Some((from, to)) => {
                        format!("{prev} {}", duration(total(model, from, to), false))
                    }
                    None => first.map_or_else(|| "Nothing yet".into(), since),
                };
                (duration(total(model, p.from, p.to), false), below)
            })
            .collect();
        let subtitle = first.map_or_else(
            || "Time spent listening, counted as you play".into(),
            |day| {
                let mut s = since(day);
                let streak = model.streak(now.date());
                if streak > 1 {
                    s.push_str(&format!(" · {streak}-day streak"));
                }
                s
            },
        );
        let p = period(kind);
        let mut range = model.range(p.from, p.to);
        range.tracks.truncate(TOP_EXPANDED);
        range.artists.truncate(TOP_EXPANDED);
        let mut note = format!("{} in all", duration(range.total, false));
        if range.phone > 0. {
            note.push_str(&format!(
                " · {} on your phone",
                duration(range.phone, false)
            ));
        }
        if range.spotify > 0. {
            note.push_str(&format!(
                " · {} from Spotify",
                duration(range.spotify, false)
            ));
        }
        let buckets = p
            .units
            .iter()
            .zip(model.series(&p))
            .enumerate()
            .map(|(i, (u, s))| bucket(kind, u, i, s))
            .collect();
        Self {
            kind,
            subtitle,
            has_history: first.is_some(),
            tiles,
            note,
            buckets,
            current: p.current,
            range,
        }
    }
}

impl Snapshot {
    fn read(s: &Session, view: &StatsView, kind: PeriodKind) -> Self {
        let merged = s.spotify_view().map(|layer| s.listening.merged(layer));
        let model = merged.as_ref().unwrap_or(&s.listening);
        Self::finish(s, view, Calculated::read(model, kind))
    }

    fn finish(s: &Session, view: &StatsView, calculated: Calculated) -> Self {
        let Calculated {
            kind,
            subtitle,
            has_history,
            tiles,
            note,
            buckets,
            current,
            range,
        } = calculated;
        let models = &s.models;
        let artists = range
            .artists
            .into_iter()
            .take(TOP_EXPANDED)
            .map(|(name, seconds)| {
                let key = norm(&name);
                let group = models
                    .catalog
                    .artists
                    .iter()
                    .find(|g| g.key.as_ref() == key);
                let cover = group
                    .and_then(|g| g.ids.first())
                    .and_then(|id| models.by_id.get(id))
                    .map(|s| s.cover.clone())
                    .unwrap_or_else(|| fallback_art(format!("artist:{key}")));
                let key = group.filter(|_| !name.is_empty()).map(|_| key);
                Rank {
                    title: if name.is_empty() {
                        "Unknown artist".into()
                    } else {
                        name
                    },
                    artist: None,
                    seconds,
                    cover,
                    key,
                    missing: "",
                }
            })
            .collect();
        let tracks = range
            .tracks
            .into_iter()
            .take(TOP_EXPANDED)
            .map(|(t, seconds)| {
                let song = models.by_id.get(&t.0);
                let (name, artist) = song.map_or((t.1.as_str(), t.2.as_str()), |s| {
                    (s.title.as_ref(), s.artist.as_ref())
                });
                Rank {
                    title: name.into(),
                    artist: Some(
                        if artist.is_empty() {
                            "Unknown artist"
                        } else {
                            artist
                        }
                        .into(),
                    ),
                    seconds,
                    key: song.map(|s| s.id.as_str().to_owned()),
                    cover: song
                        .map(|s| s.cover.clone())
                        .unwrap_or_else(|| fallback_art(t.0.clone())),
                    // An unmatched Spotify song keeps its Spotify id; it was never in the library.
                    missing: if t.0.starts_with("spotify:") {
                        "Not in your library"
                    } else {
                        "Not in your library any more"
                    },
                }
            })
            .collect();
        let chart_title = match kind {
            Day => "Today, by hour",
            Week => "This week, by day",
            Month => "This month, by day",
            Year => "This year, by month",
            All => "All time, by month",
        };
        Self {
            drawn: Instant::now(),
            kind,
            spotify_revision: s.spotify_revision,
            subtitle,
            has_history,
            tiles,
            chart_title,
            note,
            buckets,
            current,
            artists,
            tracks,
            phone: PhoneSummary::read(s, view),
        }
    }
}
struct Combined {
    local: u64,
    spotify: u64,
    model: Listening,
}
impl Combined {
    fn matches(&self, s: &Session) -> bool {
        (self.local, self.spotify) == (s.listening.revision(), s.spotify_revision)
    }
}

#[derive(Default)]
pub struct StatsView {
    snapshot: Option<Arc<Snapshot>>,
    combined: Option<Combined>,
    away_since: Option<Instant>,
    pending: Option<std::sync::mpsc::Receiver<(Combined, Calculated)>>,
    phone_users: Vec<(String, String)>,
    phone_sync_requested: bool,
    phone_connected: bool,
    reveal_phone: bool,
    phone_visible: bool,
    /// Asking before the Spotify history is taken out.
    confirm_remove: bool,
    /// Scroll the expanded ranks into view once for the self-test.
    reveal_top: bool,
    /// Whether a rank past ten was painted in Top artists and Top songs this frame.
    expanded_row_painted: [bool; 2],
}
impl StatsView {
    // Keep the last drawable snapshot. The merged dictionaries are only a
    // calculation cache, and expensive to destroy on the window thread.
    pub(crate) fn idle(
        &mut self,
        visible: bool,
        ctx: &egui::Context,
        store: &crate::storage::Storage,
    ) {
        if visible || (self.combined.is_none() && self.pending.is_none()) {
            self.away_since = None;
            return;
        }
        let elapsed = self.away_since.get_or_insert_with(Instant::now).elapsed();
        let grace = Duration::from_secs(4);
        if elapsed < grace {
            ctx.request_repaint_after(grace - elapsed);
            return;
        }
        let retired = (self.combined.take(), self.pending.take());
        store.with_profile(move |_| drop(retired));
        self.away_since = None;
    }


    /// The worker owns the cached history during calculations. Even freeing an
    /// outdated multi-year merge happens away from painting and the session lock.
    fn refresh(&mut self, ctx: &egui::Context, s: &Session, kind: PeriodKind, hover: bool) {
        use std::sync::mpsc::{self, TryRecvError};
        if let Some(rx) = &self.pending {
            match rx.try_recv() {
                Ok((combined, calculated)) => {
                    self.pending = None;
                    if combined.spotify == s.spotify_revision && calculated.kind == kind {
                        self.snapshot = Some(Arc::new(Snapshot::finish(s, self, calculated)));
                    }
                    self.combined = Some(combined);
                }
                Err(TryRecvError::Empty) => {
                    ctx.request_repaint_after(Duration::from_millis(100));
                    return;
                }
                Err(TryRecvError::Disconnected) => {
                    self.pending = None;
                    self.snapshot = Some(Arc::new(Snapshot::read(s, self, kind)));
                    return;
                }
            }
        }
        if self.snapshot.as_ref().is_some_and(|old| {
            old.kind == kind
                && old.spotify_revision == s.spotify_revision
                && (hover || old.drawn.elapsed() < REFRESH)
        }) {
            return;
        }
        let Some(layer) = s.spotify_shared() else {
            self.combined = None;
            self.snapshot = Some(Arc::new(Snapshot::read(s, self, kind)));
            return;
        };
        let previous = self.combined.take();
        let local = if previous.as_ref().is_some_and(|c| c.matches(s)) {
            None
        } else {
            Some(s.listening.clone())
        };
        let spotify = s.spotify_revision;
        let (tx, rx) = mpsc::channel();
        let wake = ctx.clone();
        let job = std::thread::Builder::new()
            .name("string-stats".into())
            .spawn(move || {
                let combined = match local {
                    Some(history) => {
                        drop(previous);
                        Combined {
                            local: history.revision(),
                            spotify,
                            model: history.merged(&layer),
                        }
                    }
                    None => previous.expect("matched history"),
                };
                let calculated = Calculated::read(&combined.model, kind);
                let _ = tx.send((combined, calculated));
                wake.request_repaint();
            });
        if job.is_ok() {
            self.pending = Some(rx);
            ctx.request_repaint_after(Duration::from_millis(100));
        } else {
            self.snapshot = Some(Arc::new(Snapshot::read(s, self, kind)));
        }
    }

    /// Exchange account choices and manual sync requests with the phone scheduler.
    pub fn sync_phone(&mut self, accounts: &[(String, String)]) -> bool {
        self.phone_connected = true;
        if self.phone_users != accounts {
            accounts.clone_into(&mut self.phone_users);
        }
        std::mem::take(&mut self.phone_sync_requested)
    }
}
pub fn show(ui: &mut Ui, v: &mut View<'_>) {
    v.views.stats.expanded_row_painted = [false; 2];
    let &(kind, _, _, _) = KINDS
        .iter()
        .find(|(_, k, _, _)| v.s.field("statsKind") == *k)
        .unwrap_or(&KINDS[1]);
    let hover = ui.rect_contains_pointer(ui.max_rect()) || egui::Popup::is_any_open(ui.ctx());
    v.views.stats.refresh(ui.ctx(), v.s, kind, hover);
    let Some(s) = v
        .views
        .stats
        .snapshot
        .clone()
        .filter(|s| s.spotify_revision == v.s.spotify_revision)
    else {
        super::heading(ui, "Stats", "READING LISTENING HISTORY…");
        return;
    };
    let &(_, key, name, _) = KINDS.iter().find(|k| k.0 == s.kind).unwrap();
    if !hover && v.views.stats.pending.is_none() {
        ui.ctx()
            .request_repaint_after(REFRESH.saturating_sub(s.drawn.elapsed()));
    }
    egui::ScrollArea::vertical()
        .id_salt("listening stats")
        .auto_shrink([false,false])
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.;
            super::heading(ui, "Stats", &s.subtitle.to_uppercase());
            periods(ui, v, &s);
            your_week(ui, v);
            if !s.has_history {
                ui.label(egui::RichText::new("Play something: the time you spend listening adds up here, with your top artists and songs").color(pal().muted));
                ui.add_space(18.);
                spotify_panel::show(ui, v);
                ui.add_space(18.);
                phone(ui, v, &s.phone);
                return;
            }
            let table = v.s.field("statsTable") == true;
            let motion = Motion::current(ui.ctx());
            let chart = motion.wave(ui.ctx(), ui.scope_id().with(("chart", key, table)));
            let ranking = motion.wave(ui.ctx(), ui.scope_id().with(("ranking", key)));
            panel().show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                let button = if table { "Chart" } else { "Table" };
                if panel_header(ui, s.chart_title, &s.note, Some(button)) {
                    v.s.set_field("statsTable", (!table).into());
                }
                if table {
                    ui.multiply_opacity(chart.at(0, 1));
                    chart::table(ui, &s);
                } else {
                    chart::bars(ui, &s, v.tint, chart);
                }
            });
            ui.add_space(18.);
            spotify_panel::show(ui, v);
            ui.add_space(18.);
            let side_by_side = ui.available_width() >= 698.;
            let expanded = |artists: bool| v.s.field(more_field(artists)) == true;
            let more = [expanded(true), expanded(false)];
            let shown = |artists: bool, rows: &[Rank]| {
                rows.len().min(if more[usize::from(!artists)] { TOP_EXPANDED } else { TOP })
            };
            let counts = [shown(true, &s.artists), shown(false, &s.tracks)];
            // Side by side, the two panels end level unless only one of them is expanded.
            let min_rows = if side_by_side && more[0] == more[1] { counts[0].max(counts[1]) } else { 0 };
            let mut ranks = |ui: &mut Ui, artists: bool| {
                let (title, all) = if artists { ("Top artists", &s.artists) } else { ("Top songs", &s.tracks) };
                let which = usize::from(!artists);
                let rows = &all[..counts[which]];
                panel().show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    let button = (all.len() > TOP).then_some(if more[which] { "Collapse" } else { "Expand" });
                    if panel_header(ui, title, &name.to_lowercase(), button) {
                        v.s.set_field(more_field(artists), (!more[which]).into());
                    }
                    if rows.is_empty() { ui.label("Nothing yet"); }
                    let extra = more[which].then(|| motion.wave(ui.ctx(), ui.scope_id().with(("extra ranks", which, key))));
                    for (rank, item) in rows.iter().enumerate() {
                        let mut progress = ranking.at(rank, TOP);
                        if let Some(wave) = extra && rank >= TOP {
                            progress = progress.min(wave.at(rank - TOP, TOP));
                        }
                        if rank_row(ui, v, which, rank, item, rows[0].seconds, progress) && let Some(id) = &item.key {
                            if artists { v.go(Route::Artist(id.as_str().into())); }
                            else { play_ranked_song(v, rows, id, key, name); }
                        }
                    }
                    ui.add_space(54. * min_rows.saturating_sub(rows.len()) as f32);
                });
            };
            if side_by_side {
                ui.spacing_mut().item_spacing.x = 18.;
                ui.columns(2, |cols| {
                    ranks(&mut cols[0], true);
                    ranks(&mut cols[1], false);
                });
            } else {
                ranks(ui, true);
                ui.add_space(18.);
                ranks(ui, false);
            }
            ui.add_space(18.);
            phone(ui, v, &s.phone);
        });
}

/// The saved field that says whether Top artists or Top songs is expanded.
fn more_field(artists: bool) -> &'static str {
    if artists {
        "statsMoreArtists"
    } else {
        "statsMoreSongs"
    }
}

fn play_ranked_song(v: &mut View<'_>, rows: &[Rank], id: &str, period: &str, name: &str) {
    if v.s.state.queue.current() == Some(id) {
        v.s.toggle(v.player);
    } else {
        let ids: Vec<_> = rows.iter().filter_map(|r| r.key.clone()).collect();
        if let Some(idx) = ids.iter().position(|k| k == id) {
            let context = serde_json::json!({
                "kind": "recent", "key": format!("top-{period}"), "name": format!("Top songs, {}",name.to_lowercase())
            });
            v.s.play_ids(v.player, &ids, idx as isize, context);
        }
    }
}

/// The totals, which are also how the period below them is chosen.
fn periods(ui: &mut Ui, v: &mut View<'_>, snapshot: &Snapshot) {
    let wave = Motion::current(ui.ctx()).wave(ui.ctx(), ui.scope_id().with("totals"));
    let cols = tile_columns(ui.available_width());
    let room = (ui.available_width() - 12. * (cols - 1) as f32) / cols as f32 - 32.;
    let size = total_size(ui.painter(), &snapshot.tiles, room);
    for (row, kinds) in KINDS.chunks(cols).enumerate() {
        if row > 0 {
            ui.add_space(12.);
        }
        let row = row * cols;
        // A last row with fewer totals gives them the whole width.
        let width = (ui.available_width() - 12. * (kinds.len() - 1) as f32) / kinds.len() as f32;
        let (_, rect) = ui.allocate_space(vec2(ui.available_width(), 102.));
        for (col, &(kind, key, title, _)) in kinds.iter().enumerate() {
            let r = area(
                rect.left() + col as f32 * (width + 12.),
                rect.top(),
                width,
                102.,
            );
            let selected = kind == snapshot.kind;
            let progress = wave.at(row + col, KINDS.len());
            let total = &snapshot.tiles[row + col];
            if total_card(ui, r, key, title, total, size, selected, progress, v.tint).clicked() {
                v.s.set_field("statsKind", key.into());
            }
        }
    }
}
/// One period's total over what it's compared with.
#[allow(clippy::too_many_arguments)]
fn total_card(
    ui: &mut Ui,
    r: egui::Rect,
    key: &str,
    title: &str,
    (total, below): &(String, String),
    size: f32,
    selected: bool,
    progress: f32,
    tint: Tint,
) -> egui::Response {
    let resp = ui.interact(r, ui.scope_id().with(("tile", key)), egui::Sense::click());
    resp.widget_info(|| {
        egui::WidgetInfo::selected(egui::Role::RadioButton, true, selected, format!("{title}, {total}"))
    });
    let light = ui::feedback(&resp, resp.hovered() || resp.has_focus());
    let border = if selected {
        tint.ink(0.62 + 0.18 * light)
    } else {
        pal().hair2.lerp_to_gamma(tint.ink(0.45), light)
    };
    let mut painter = ui.painter().clone();
    painter.multiply_opacity(0.5 + 0.5 * progress);
    let p = &painter;
    p.rect(
        r,
        0,
        if selected {
            tint.ink(0.06 + 0.02 * light)
        } else {
            stats_panel().lerp_to_gamma(pal().raised, light)
        },
        (1., border),
        StrokeKind::Inside,
    );
    let r = r.translate(vec2(0., 6. * (1. - progress)));
    let inner = r.shrink2(vec2(16., 0.));
    let band = |lo, hi| inner.with_min_y(r.top() + lo).with_max_y(r.top() + hi);
    let ink = if selected { tint.ink(1.) } else { pal().secondary };
    ui::label(p, band(0., 46.), &title.to_uppercase(), "HUD", 11.5, ink);
    ui::label(p, band(28., 76.), total, "Strong", size, pal().text);
    ui::label(p, band(65., 95.), below, "Mono", 11., pal().muted);
    resp
}
/// The size the totals are written at: 24, or smaller together so the longest of them fits in `room`.
fn total_size(p: &egui::Painter, totals: &[(String, String)], room: f32) -> f32 {
    let widest = totals
        .iter()
        .map(|(total, _)| ui::labels::unwrapped(p, total, font("Strong", 24.), pal().text).size().x)
        .fold(0., f32::max);
    // Down to the half pixel below, so rounding never asks for more than there is.
    if widest <= room { 24. } else { (48. * room / widest).floor() / 2. }
}
/// How many totals share a row: all five once "Last month 120 hr 45 min" fits under each.
fn tile_columns(width: f32) -> usize {
    match width {
        w if w >= 990. => 5,
        w if w >= 620. => 3,
        _ => 2,
    }
}
/// The Stats panels' fill: near-black, in the theme's tone.
fn stats_panel() -> egui::Color32 {
    tone(egui::Color32::from_rgb(8, 8, 10))
}
fn panel() -> egui::Frame {
    egui::Frame::new()
        .fill(stats_panel())
        .stroke((1., pal().hair2))
        .inner_margin(egui::Margin::symmetric(21, 19))
}
fn panel_header(ui: &mut Ui, title: &str, note: &str, button: Option<&str>) -> bool {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 26.), egui::Sense::hover());
    let t = ui.painter().text(
        r.left_center() + vec2(0., 1.5),
        Align2::LEFT_CENTER,
        title.to_uppercase(),
        font("HUD", 12.),
        pal().text,
    );
    // Wide enough for its label: "Collapse" is longer than "Table".
    let width = button.map_or(0., |b| {
        let label =
            ui.painter()
                .layout_no_wrap(b.to_uppercase(), font("HUD", 11.), pal().secondary);
        (label.size().x + 20.).max(57.)
    });
    let end = r.right() - if button.is_some() { width + 10. } else { 0. };
    let detail = ui
        .painter()
        .layout_no_wrap(note.into(), font("Mono", 11.), pal().muted);
    let n = Align2::RIGHT_CENTER.anchor_size(pos2(end, r.center().y), detail.size());
    if n.left() < t.right() + 12. {
        ui.label(mono(note, 11.).color(pal().muted));
    } else {
        ui.painter().galley(n.min, detail, pal().muted);
    }
    if n.left() > t.right() + 25. {
        ui.painter().hline(
            t.right() + 12. ..=n.left() - 10.,
            r.center().y,
            (1., pal().hair),
        );
    }
    ui.add_space(13.);
    button.is_some_and(|b| {
        let rect = area(r.right() - width, r.top(), width, 26.);
        // Keyed by the panel too: both top lists have an Expand.
        let re = ui::hit(ui, rect, (title, b), b);
        let light = ui::feedback(&re, re.hovered() || re.has_focus());
        if light > 0. {
            ui.painter()
                .rect_filled(rect, 0, pal().raised.gamma_multiply(light));
        }
        ui.painter().text(
            rect.center() + vec2(0., 1.5),
            Align2::CENTER_CENTER,
            b.to_uppercase(),
            font("HUD", 11.),
            pal().secondary,
        );
        re.clicked()
    })
}
fn rank_row(
    ui: &mut Ui,
    v: &mut View<'_>,
    which: usize,
    i: usize,
    item: &Rank,
    max: f64,
    progress: f32,
) -> bool {
    let (r, response) =
        ui.allocate_exact_size(vec2(ui.available_width(), 54.), egui::Sense::click());
    if which == 0 && i == TOP + 1 && std::mem::take(&mut v.views.stats.reveal_top) {
        ui.scroll_to_rect_animation(
            r,
            Some(egui::Align::BOTTOM),
            egui::style::ScrollAnimation::none(),
        );
    }
    if !ui.is_rect_visible(r) {
        return false;
    }
    let light = ui::feedback(&response, response.hovered() && item.key.is_some());
    let mut painter = ui.painter().clone();
    painter.multiply_opacity(0.4 + 0.6 * progress);
    let p = &painter;
    if light > 0. {
        p.rect_filled(r, 0, pal().raised.gamma_multiply(light));
    }
    p.text(
        pos2(r.left() + 25., r.center().y),
        Align2::RIGHT_CENTER,
        (i + 1).to_string(),
        font("Mono", 12.),
        pal().muted,
    );
    let art = area(r.left() + 38., r.top() + 7., 40., 40.);
    let round = if item.artist.is_none() {
        CornerRadius::same(20)
    } else {
        CornerRadius::ZERO
    };
    p.rect_filled(art, round, pal().raised);
    if let Some(cover) = v
        .covers
        .get_row(&item.cover, art.width(), v.mono.then_some(v.tint))
    {
        egui::Image::new(&cover.cover)
            .corner_radius(round)
            .tint(white(0.4 + 0.6 * progress))
            .paint_at(ui, art);
    }
    let text = item.key.is_some() || item.artist.is_none();
    let end = p.text(
        pos2(r.right() - 7., r.center().y),
        Align2::RIGHT_CENTER,
        duration(item.seconds, true),
        font("Mono", 12.),
        if text { pal().secondary } else { pal().muted },
    );
    let x = art.right() + 12.;
    let w = (end.left() - x - 12.).max(1.);
    let y = if item.artist.is_some() {
        r.top() + 4.
    } else {
        r.top() + 11.
    };
    ui::label(
        p,
        area(x, y, w, 21.),
        &item.title,
        "Strong",
        13.5,
        if text { pal().text } else { pal().muted },
    );
    if let Some(artist) = &item.artist {
        ui::label(
            p,
            area(x, y + 20., w, 15.),
            artist,
            "Mono",
            10.5,
            pal().muted,
        );
    }
    let bar = area(
        x,
        if item.artist.is_some() {
            r.bottom() - 9.
        } else {
            y + 25.
        },
        w,
        4.,
    );
    p.rect_filled(bar, 2, pal().panel2);
    let fill = bar.with_max_x(x + w * (item.seconds / max.max(0.1)) as f32 * progress);
    if fill.width() > 0. {
        ui::glow(p, fill, 2., 8., v.tint.ink(if text { 0.3 } else { 0.12 }));
        p.rect_filled(fill, 2, v.tint.ink(if text { 0.94 } else { 0.55 }));
    }
    if i >= TOP && ui.clip_rect().contains(r.center()) {
        v.views.stats.expanded_row_painted[which] = true;
    }
    if item.key.is_some() {
        response
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .clicked()
    } else {
        if !item.missing.is_empty() {
            response.on_hover_text(item.missing);
        }
        false
    }
}
fn phone_note(phone: &serde_json::Value) -> String {
    let plays = phone["plays"].as_u64().unwrap_or(0);
    let noun = if plays == 1 { "play" } else { "plays" };
    let mut note = format!(
        "Phone listening comes from Navidrome on this PC: {plays} {noun} counted, as whole songs"
    );
    if let Some(at) = phone["at"].as_i64().filter(|&at| at > 0) {
        let elapsed = Local::now().timestamp_millis().saturating_sub(at).max(0);
        let minutes = (elapsed + 30_000) / 60_000;
        let ago = match minutes {
            0 => "just now".into(),
            1..60 => format!("{minutes} min ago"),
            _ => format!("{} h ago", (minutes + 30) / 60),
        };
        note.push_str(&format!(" · checked {ago}"));
    }
    if phone["error"].as_str().is_some_and(|s| !s.is_empty()) {
        note.push_str(" · couldn't read it last time");
    }
    note.push_str(" ·");
    note
}
struct PhoneSummary {
    show_status: bool,
    note: String,
    users: Vec<(String, String)>,
}
impl PhoneSummary {
    fn read(s: &Session, view: &StatsView) -> Self {
        let phone = s.field("phone");
        let read_failed = phone["error"].as_str().is_some_and(|s| !s.is_empty());
        let note = phone_note(phone);
        Self {
            show_status: phone["found"] == true || read_failed,
            note,
            users: view.phone_users.clone(),
        }
    }
}
fn phone(ui: &mut Ui, v: &mut View<'_>, summary: &PhoneSummary) {
    let enabled = v.s.setting("phoneStats") != false;
    if enabled && !summary.show_status {
        return;
    }
    let chosen = v.s.setting("phoneUser").as_str().unwrap_or("").to_owned();
    let selected = summary.users.iter().find(|(id, _)| id == &chosen);
    let picker =
        enabled && (summary.users.len() > 1 || (!summary.users.is_empty() && selected.is_none()));
    let group = ui.vertical(|ui| {
        if picker {
            ui.horizontal(|ui| {
                ui.label(mono("Count phone listening for",11.).color(pal().muted));
                let name = selected.map_or("Choose your Navidrome account", |(_,name)|name.as_str());
                egui::ComboBox::from_id_salt("phone listener").selected_text(name).show_ui(ui, |ui| {
                    for (id,name) in &summary.users {
                        if ui.selectable_label(*id==chosen,name).clicked() {
                            v.s.set_setting("phoneUser",id.clone().into());
                            v.views.stats.phone_sync_requested = true;
                        }
                    }
                });
            });
            ui.add_space(8.);
            if selected.is_none() {return;}
        }
        let (note, action) = if enabled { (summary.note.as_str(), "stop counting") } else { ("Phone listening isn't counted ·", "count it") };
        ui.horizontal_wrapped(|ui| {
            ui.label(mono(note,11.).color(pal().muted)).on_hover_text("Navidrome reports a song after it has played about halfway, so a phone play counts as the whole song.");
            if ui.link(mono(action,11.).color(pal().muted)).clicked() {
                v.s.set_setting("phoneStats", (!enabled).into());
                v.views.stats.phone_sync_requested = !enabled;
            }
        });
    });
    v.views.stats.phone_visible = ui.clip_rect().contains_rect(group.response.rect);
    if v.views.stats.reveal_phone {
        group.response.scroll_to_me(Some(egui::Align::Max));
        v.views.stats.reveal_phone = false;
    }
}

#[cfg(test)]
mod locale_tests {
    use super::*;
    #[test]
    fn week_uses_the_reference_territory_boundaries() {
        let cases = [
            ("is-IS", Weekday::Sun),
            ("ar-AE", Weekday::Mon),
            ("is", Weekday::Sun),
            ("dv-MV", Weekday::Fri),
            ("zh-Hant", Weekday::Sun),
            ("quz", Weekday::Sun),
            ("en-US-u-fw-mon", Weekday::Mon),
            ("ar-AE-u-rg-uszzzz", Weekday::Sun),
            ("ar-EG-u-ca-iso8601", Weekday::Mon),
        ];
        assert_eq!(
            cases.map(|(tag, _)| week_start_for_language(tag)),
            cases.map(|(_, day)| day)
        );
    }
    #[test]
    fn week_follows_the_display_language() {
        assert_eq!(week_start_for_language("en-GB"), Weekday::Mon);
        assert_eq!(week_start_for_language("en-US"), Weekday::Sun);
        assert_eq!(week_start_for_language("ar-EG"), Weekday::Sat);
    }

    #[test]
    fn a_total_and_its_comparison_fit_every_card() {
        // "Last month 120 hr 45 min" in 11 px Mono, and the card's 16 px margins.
        let needed = 24. * 6.45 + 32.;
        for width in 480..1600 {
            let width = width as f32;
            let cols = tile_columns(width);
            let card = (width - 12. * (cols - 1) as f32) / cols as f32;
            assert!(card >= needed, "{cols} cards of {card} in {width}");
        }
        assert_eq!(tile_columns(1092.), 5, "one row at the size String opens at");
    }

    #[test]
    fn a_total_of_thousands_of_hours_is_never_cut() {
        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        let tiles: Vec<_> = ["15 min", "45 min", "120 hr 45 min", "8784 hr 45 min", "10000 hr 45 min"]
            .map(|total| (total.to_owned(), String::new()))
            .into();
        let output = ctx.run_ui(Default::default(), |ui| {
            for width in 480..1600 {
                let cols = tile_columns(width as f32);
                let room = (width as f32 - 12. * (cols - 1) as f32) / cols as f32 - 32.;
                let size = total_size(ui.painter(), &tiles, room);
                assert!((16. ..=24.).contains(&size), "{size} px text in {width}");
                for (total, _) in &tiles {
                    let r = area(0., 0., room, 48.);
                    let drawn = ui::spaced(ui.painter(), r, total, "Strong", size, 0., pal().text, Align2::LEFT_CENTER);
                    let whole = ui.painter().layout_no_wrap(total.clone(), font("Strong", size), pal().text);
                    assert!(drawn.width() + 0.5 >= whole.size().x, "{total} was cut in {width}");
                }
            }
            assert_eq!(total_size(ui.painter(), &tiles[..3], 156.), 24., "ordinary totals keep their size");
        });
        output.drop_without_applying_deltas();
    }

    #[test]
    fn a_screen_reader_hears_which_total_is_chosen() {
        use egui::accesskit::{Role, Toggled};
        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        ctx.enable_accesskit();
        let output = ctx.run_ui(Default::default(), |ui| {
            for (i, (title, total)) in [("This week", "45 min"), ("All time", "2 hr 30 min")].into_iter().enumerate() {
                let r = area(i as f32 * 212., 0., 200., 102.);
                let total = (total.to_owned(), String::new());
                total_card(ui, r, title, title, &total, 24., i == 1, 1., Tint::Mono);
            }
        });
        let nodes = &output.platform_output.accesskit_update.as_ref().expect("accessible nodes").nodes;
        let mut heard: Vec<_> = nodes
            .iter()
            .filter(|(_, n)| n.role() == Role::RadioButton)
            .map(|(_, n)| (n.label().unwrap_or_default().to_owned(), n.toggled()))
            .collect();
        heard.sort_by(|a, b| a.0.cmp(&b.0));
        assert_eq!(
            heard,
            [
                ("All time, 2 hr 30 min".to_owned(), Some(Toggled::True)),
                ("This week, 45 min".to_owned(), Some(Toggled::False)),
            ]
        );
        output.drop_without_applying_deltas();
    }

    #[test]
    fn listening_dated_after_today_counts_as_no_time_yet() {
        // The first plays were recorded with the PC's clock ahead: All time runs from then back to today.
        let song = string_core::stats::Track("a".into(), "Glass Orbit".into(), "Test Signal".into());
        let mut model = Listening::default();
        assert!(model.add(&song, 20., Local::now().naive_local() + chrono::Days::new(400)));
        let page = Calculated::read(&model, Week);
        assert_eq!(page.tiles.iter().map(|t| t.0.as_str()).collect::<Vec<_>>(), ["0 min"; 5]);
    }

    #[test]
    fn phone_status_uses_middle_dots_before_the_check_error_and_link() {
        let phone = serde_json::json!({"plays":1,"at":Local::now().timestamp_millis(),"error":"unavailable"});
        assert!(phone_note(&phone).ends_with(" · checked just now · couldn't read it last time ·"));
    }
}

/// "Your week": opens last full week's recap (a toast says when it had too little listening).
fn your_week(ui: &mut Ui, v: &mut View<'_>) {
    let monday = string_core::stats::last_full_week(Local::now().date_naive());
    let sunday = monday + chrono::Days::new(6);
    ui.add_space(22.);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 12.;
        if crate::ui::panel::Btn::new("Your week", v.tint)
            .sm()
            .show(ui)
            .clicked()
        {
            crate::screens::recap::open(v, monday);
        }
        ui.label(
            egui::RichText::new(format!(
                "last week, {} – {}",
                monday.format("%a %-d %b"),
                sunday.format("%a %-d %b")
            ))
            .font(font("Mono", 11.))
            .color(pal().muted),
        );
    });
    ui.add_space(16.);
}
