//! Matching a Spotify history to the library's songs and artists. Nothing here is stored: Stats resolves again
//! whenever the library changes, so a song added later picks up its old Spotify plays.
//!
//! A wrong match silently moves hours to the wrong song or artist, so matching is conservative: names must agree,
//! anything ambiguous stays a Spotify song, and names that differ join only through links the person sets by hand.

use std::collections::{HashMap, HashSet};
use string_core::stats::{Listening, Track};

/// How much of a history is the person's own songs, in seconds (the layer stores seconds, not play counts).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Resolved {
    pub matched_seconds: f64,
    pub seconds: f64,
}

/// A library song as matching sees it: the names and id String plays it under, and its album.
#[derive(Debug, Clone, PartialEq)]
pub struct LibrarySong {
    pub track: Track,
    pub album: String,
}
impl From<Track> for LibrarySong {
    fn from(track: Track) -> Self {
        LibrarySong {
            track,
            album: String::new(),
        }
    }
}

/// Most titles have one spelling, and most credits name one artist. Store
/// those strings once, adding the other comparisons only when they differ.
struct Keys {
    title: String,
    credit: String,
    album: String,
    versions: Option<Box<Versions>>,
    artists: Option<Box<Artists>>,
}
struct Versions {
    /// The title as written, as spelling ("home - 2018 remaster").
    exact: String,
    /// As written without remaster notes ("home feat cora").
    written: String,
    /// Guests normalized and in order, or empty.
    guest: String,
}
struct Artists {
    main: String,
    /// The first of two or more names a credit joins ("north" for "North, West").
    lead: String,
    solo: bool,
}
impl Keys {
    fn of(title: &str, artist: &str, album: &str) -> Keys {
        // Plain ASCII has no context-sensitive lowercasing. Without groups
        // or preserved punctuation all three forms use the same letters.
        let (title, versions) = if title.is_ascii()
            && !title.contains(|c| matches!(c, '(' | '[') || MARKS.contains(&c))
        {
            (spelling(title), None)
        } else {
            let name = normalize_title(title);
            let exact = spelling(title);
            let written = spelling(&without_remaster(title));
            let guest = guest(title);
            let versions = (exact != name || written != name || !guest.is_empty()).then(|| {
                Box::new(Versions {
                    exact,
                    written,
                    guest,
                })
            });
            (name, versions)
        };
        let credit = spelling(artist);
        // With no joining punctuation, each possible word separator is
        // still a word after folding, including at either end of the credit.
        let artists = if artist.is_ascii()
            && !artist.contains(MARKS)
            && !credit
                .split(' ')
                .any(|w| matches!(w, "feat" | "ft" | "x" | "with"))
        {
            None
        } else {
            let main = main_artist(artist);
            let lead = lead_artist(artist);
            let marked = artist.contains(|c: char| MARKS.contains(&c) && c != '-');
            let solo = !marked && lead.is_empty() && normalize_text(artist) == main;
            (main != credit || !solo).then(|| Box::new(Artists { main, lead, solo }))
        };
        Keys {
            title,
            credit,
            album: spelling(album),
            versions,
            artists,
        }
    }
    fn exact(&self) -> &str {
        self.versions.as_ref().map_or(&self.title, |v| &v.exact)
    }
    fn written(&self) -> &str {
        self.versions.as_ref().map_or(&self.title, |v| &v.written)
    }
    fn guest(&self) -> &str {
        self.versions.as_ref().map_or("", |v| &v.guest)
    }
    fn main(&self) -> &str {
        self.artists.as_ref().map_or(&self.credit, |a| &a.main)
    }
    fn lead(&self) -> &str {
        self.artists.as_ref().map_or("", |a| &a.lead)
    }
    fn solo(&self) -> bool {
        self.artists.as_ref().is_none_or(|a| a.solo)
    }
    /// Two versions naming different guests are different recordings ("(feat. Ena)", "(feat. Yui)").
    fn guests_differ(&self, other: &Keys) -> bool {
        !self.guest().is_empty() && !other.guest().is_empty() && self.guest() != other.guest()
    }
}

/// One library song with the keys matching compares.
struct Candidate {
    track: Track,
    keys: Keys,
}

// The exact strings live on each candidate. Store one row number per
// name pair, and a list of later copies only for pairs with duplicates.
type Names = fn(&Keys) -> (&str, &str);
struct Index {
    first: string_core::slots::Slots,
    later: HashMap<usize, Vec<usize>>,
    names: Names,
}
impl Index {
    fn new(songs: &[Candidate], names: Names) -> Self {
        let mut first = string_core::slots::Slots::with_capacity(songs.len());
        let mut later: HashMap<usize, Vec<usize>> = HashMap::new();
        let pair = |i: usize| names(&songs[i].keys);
        for i in 0..songs.len() {
            let row = first.first_or_insert(pair(i), i, pair);
            if row != i {
                later.entry(row).or_default().push(i);
            }
        }
        Self {
            first,
            later,
            names,
        }
    }
    fn get(
        &self,
        songs: &[Candidate],
        title: &str,
        artist: &str,
    ) -> Option<impl Iterator<Item = usize>> {
        let first = self
            .first
            .get_by((title, artist), |i| (self.names)(&songs[i].keys))?;
        Some(std::iter::once(first).chain(self.later.get(&first).into_iter().flatten().copied()))
    }
}

/// The library's songs indexed for matching, and its artist spellings.
pub struct Matcher {
    songs: Vec<Candidate>,
    /// (title, main artist) → songs, in library order.
    by_artist: Index,
    /// (title, whole credit) → songs, in library order.
    by_credit: Index,
    /// Only explicit song links consult the as-written title and credit.
    by_written: std::sync::OnceLock<Index>,
    /// Whole credit → the library's spelling.
    artists: HashMap<String, String>,
}

impl Matcher {
    /// Songs arrive in library order. The first of duplicates wins.
    pub fn new<S: Into<LibrarySong>>(songs: impl IntoIterator<Item = S>) -> Matcher {
        let iter = songs.into_iter();
        let mut rows = Vec::with_capacity(iter.size_hint().0);
        let mut artists = HashMap::new();
        for song in iter {
            let LibrarySong { track, album } = song.into();
            let keys = Keys::of(&track.1, &track.2, &album);
            if !keys.credit.is_empty() && !artists.contains_key(&keys.credit) {
                artists.insert(keys.credit.clone(), track.2.clone());
            }
            if !keys.title.is_empty() {
                rows.push(Candidate { track, keys });
            }
        }
        Matcher {
            by_artist: Index::new(&rows, |k| (&k.title, k.main())),
            by_credit: Index::new(&rows, |k| (&k.title, &k.credit)),
            by_written: Default::default(),
            songs: rows,
            artists,
        }
    }
    /// A Spotify song's keys, when its title normalizes to something: a title that is only punctuation or a credit
    /// would match any such song by the artist.
    fn play(history: &Listening, t: &Track) -> Option<Keys> {
        let keys = Keys::of(&t.1, &t.2, history.album(&t.0).unwrap_or(""));
        (!keys.title.is_empty()).then_some(keys)
    }

    /// Of `found`, the song that agrees most with `p`: the same whole credit first, then the guest the play names,
    /// then the same album (the live album's copy for a live play), then the title exactly as written ("Home - 2018
    /// Remaster"), then as written without remaster notes ("(feat. Cora)" over "(feat. Ben)"); library order between
    /// copies that agree as much. Songs naming another guest than the play are never chosen.
    fn best(&self, found: impl Iterator<Item = usize>, credit: &str, p: &Keys) -> Option<&Track> {
        let score = |c: &Keys| {
            16 * u8::from(c.credit == credit)
                + 8 * u8::from(!p.guest().is_empty() && c.guest() == p.guest())
                + 4 * u8::from(!p.album.is_empty() && c.album == p.album)
                + 2 * u8::from(c.exact() == p.exact())
                + u8::from(c.written() == p.written())
        };
        let mut copies = found
            .map(|i| &self.songs[i])
            .filter(|c| !c.keys.guests_differ(p));
        let first = copies.next()?;
        let Some(second) = copies.next() else {
            // The only compatible copy always wins, whatever its score.
            return Some(&first.track);
        };
        let mut best = (first, score(&first.keys));
        for c in std::iter::once(second).chain(copies) {
            let rank = score(&c.keys);
            if rank > best.1 {
                best = (c, rank);
            }
        }
        Some(&best.0.track)
    }

    /// A play's library song: the one a song link names; else, for an artist link, the same title by the library
    /// artist it names; else the same title by the same artist (see `by_name`).
    fn find(&self, p: &Keys, links: &Links) -> Option<&Track> {
        if let Some(to) = links.songs.get(p.exact(), &p.credit)
            && let Some(found) = self
                .by_written
                .get_or_init(|| Index::new(&self.songs, |k| (k.exact(), &k.credit)))
                .get(&self.songs, &to.0, &to.1)
        {
            // A song link is the person's own decision: the song it names, on the play's album if it has copies.
            let named = Keys {
                title: to.0.clone(),
                credit: to.1.clone(),
                album: p.album.clone(),
                versions: None,
                artists: None,
            };
            if let Some(song) = self.best(found, &to.1, &named) {
                return Some(song);
            }
        }
        // An artist link to a name the library has decides: the play is theirs or no one's. One to a name the
        // library lacks is passed over.
        if let Some(credit) = links.artists.get(&p.credit)
            && self.artists.contains_key(credit)
        {
            return self
                .by_credit
                .get(&self.songs, &p.title, credit)
                .and_then(|f| self.best(f, credit, p));
        }
        self.by_name(p)
    }

    /// The same title by the same artist: the whole credit first, then the main artist. A play credited to two or
    /// more names takes its own credit or its lead artist alone, never another credit ("North & West" is not
    /// "North & South", "North+" is not "North"). When the songs left are by more than one credit, the album must
    /// choose, or nothing matches.
    fn by_name(&self, p: &Keys) -> Option<&Track> {
        // A play with no artist name is never matched by artist.
        if p.credit.is_empty() {
            return None;
        }
        if let Some(found) = self.by_credit.get(&self.songs, &p.title, &p.credit) {
            return self.best(found, &p.credit, p);
        }
        if p.main().is_empty() {
            return None;
        }
        // One artist alone takes their own songs or a duet they lead ("North" takes "North & South", never
        // "North/West" or "North+"); a credit joining names takes its lead's own songs.
        let fits = |c: &Keys| {
            if p.solo() {
                c.solo() || c.lead() == p.main()
            } else {
                c.solo() && !p.lead().is_empty() && normalize_text(&c.credit) == p.lead()
            }
        };
        // Which credits it could be is decided before songs naming other guests are left out (`best` leaves them
        // out): leaving out one credit's copy never makes another credit the match.
        let found: Vec<usize> = self
            .by_artist
            .get(&self.songs, &p.title, p.main())?
            .filter(|&i| fits(&self.songs[i].keys))
            .collect();
        let unambiguous = |rows: &[usize]| {
            rows.split_first().is_some_and(|(&first, rest)| {
                let credit = &self.songs[first].keys.credit;
                rest.iter().all(|&i| self.songs[i].keys.credit == *credit)
            })
        };
        if found.is_empty() {
            return None;
        }
        if unambiguous(&found) {
            return self.best(found.into_iter(), &p.credit, p);
        }
        let on_album: Vec<usize> = found
            .iter()
            .copied()
            .filter(|&i| !p.album.is_empty() && self.songs[i].keys.album == p.album)
            .collect();
        if unambiguous(&on_album) {
            return self.best(on_album.into_iter(), &p.credit, p);
        }
        None
    }

    pub fn resolve(&self, history: &Listening) -> (Listening, Resolved) {
        let links = links(history);
        let mut matched = HashSet::new();
        let out = history.remap_names(|t| {
            let p = Self::play(history, t);
            if let Some(song) = p.as_ref().and_then(|p| self.find(p, &links)) {
                matched.insert(song.0.as_str());
                return (song.0.as_str(), song.1.as_str(), song.2.as_str());
            }
            // An artist name that comes to nothing (an emoji) is never shown under a library artist.
            let fallback;
            let credit = if let Some(p) = &p {
                p.credit.as_str()
            } else {
                fallback = spelling(&t.2);
                &fallback
            };
            let artist = links
                .artists
                .get(credit)
                .and_then(|to| self.artists.get(to))
                .or_else(|| {
                    (!credit.is_empty())
                        .then(|| self.artists.get(credit))
                        .flatten()
                })
                .unwrap_or(&t.2);
            (t.0.as_str(), t.1.as_str(), artist.as_str())
        });
        let ids: Vec<bool> = out
            .tracks()
            .map(|t| matched.contains(t.0.as_str()))
            .collect();
        let mut resolved = Resolved {
            matched_seconds: 0.,
            seconds: 0.,
        };
        for day in out.days().values() {
            for (&i, &secs) in &day.t {
                resolved.seconds += secs;
                if ids.get(i) == Some(&true) {
                    resolved.matched_seconds += secs;
                }
            }
        }
        (out, resolved)
    }
}

/// The history's own top-level key for links set by hand.
const LINKS: &str = "sameAs";

/// Links the person set by hand, as `spelling`. Only these join names that differ: automatic matching can't tell a
/// name written in another script from a label's or a compilation's credit, and a wrong join silently moves hours.
type SongName = (String, String); // whole written title and credit

/// A hand link is uncommon. Keep one table of them and check both names by
/// reference, without copying a title and artist for every song in the history.
#[derive(Default)]
struct SongLinks {
    positions: string_core::slots::Slots,
    rows: Vec<(SongName, SongName)>,
}
fn source_name(link: &(SongName, SongName)) -> (&str, &str) {
    let (title, artist) = &link.0;
    (title, artist)
}
impl SongLinks {
    fn insert(&mut self, from: SongName, to: SongName) {
        let i = self.positions.first_or_insert(
            (from.0.as_str(), from.1.as_str()),
            self.rows.len(),
            |i| source_name(&self.rows[i]),
        );
        if i == self.rows.len() {
            self.rows.push((from, to));
        } else {
            self.rows[i].1 = to;
        }
    }
    fn get(&self, title: &str, artist: &str) -> Option<&SongName> {
        let i = self
            .positions
            .get_by((title, artist), |i| source_name(&self.rows[i]))?;
        Some(&self.rows[i].1)
    }
}

#[derive(Default)]
struct Links {
    songs: SongLinks,
    /// Spotify credit → library credit.
    artists: HashMap<String, String>,
}

#[test]
fn compact_keys_agree_with_independent_title_and_artist_rules() {
    for text in [
        "",
        "Simple",
        "Day & Night",
        "High/Low",
        "C#",
        "O'Roarke",
        "O’Riley",
        " - 2001 Remaster",
        "A [feat. Sam]",
        "A (with Chris)",
        "X (feat. Ada, Take 2)",
        "Carò",
        "雨",
        "ΝΕΟΣ",
        "A feat. B",
        " ft. ",
        "X with Y",
        "A x ",
        "B X C",
        "A - B",
        "A,B",
        "A + B",
        "Ghost; Sara",
        "Jay-Z",
        "Foo\u{2013}Bar",
        "💿",
    ] {
        let k = Keys::of(text, text, text);
        assert_eq!(k.title, normalize_title(text));
        assert_eq!(k.exact(), spelling(text));
        assert_eq!(k.written(), spelling(&without_remaster(text)));
        assert_eq!(k.guest(), guest(text));
        assert_eq!(k.main(), main_artist(text));
        assert_eq!(k.credit, spelling(text));
        assert_eq!(k.lead(), lead_artist(text));
        let marked = text.contains(|c: char| MARKS.contains(&c) && c != '-');
        assert_eq!(
            k.solo(),
            !marked && lead_artist(text).is_empty() && normalize_text(text) == main_artist(text)
        );
        assert_eq!(k.album, spelling(text));
    }
    let plain = Keys::of("Under the Sky", "The Band", "Live");
    assert!(plain.versions.is_none() && plain.artists.is_none());
}

#[test]
fn lookup_preserves_library_order_and_only_song_links_need_exact_titles() {
    let matcher = Matcher::new(
        ["First", "First", "Other", "First"]
            .into_iter()
            .enumerate()
            .map(|(n, name)| LibrarySong {
                track: Track(format!("id{n}"), name.into(), "Band".into()),
                album: if n == 3 { "Live" } else { "Studio" }.into(),
            }),
    );
    let mut links = Links::default();
    let play = Keys::of("First", "Band", "");
    assert_eq!(matcher.find(&play, &links).unwrap().0, "id0");
    assert_eq!(
        matcher
            .by_credit
            .get(&matcher.songs, &play.title, &play.credit)
            .unwrap()
            .collect::<Vec<_>>(),
        [0, 1, 3]
    );
    assert!(matcher.by_written.get().is_none());
    let linked = Keys::of("New", "Band", "Live");
    let source = (linked.exact().to_owned(), linked.credit.clone());
    links
        .songs
        .insert(source.clone(), ("other".into(), play.credit.clone()));
    assert_eq!(matcher.find(&linked, &links).unwrap().0, "id2");
    links
        .songs
        .insert(source, (play.exact().to_owned(), play.credit.clone()));
    assert_eq!(links.songs.rows.len(), 1);
    assert_eq!(matcher.find(&linked, &links).unwrap().0, "id3");
    assert!(matcher.by_written.get().is_some());
    assert_eq!(matcher.find(&play, &links).unwrap().0, "id0");
}

/// `"sameAs"` in the history's top-level object, kept by imports like any top-level key:
/// - `{ "title", "artist", "as": { "title", "artist" } }` counts one song as a library song (a re-upload, or a cover
///   the person counts as the original);
/// - `{ "artist", "as": { "artist" } }` counts every song credited so as the library artist's (a name written in
///   another script).
///
/// Both ends name the whole title and credit as written, so a link for a duet leaves the singer's solo songs alone,
/// and one for a "(feat. Ena)" version leaves the "(feat. Yui)" one alone. A link with other keys, or with an empty
/// name, is passed over.
fn links(history: &Listening) -> Links {
    let text = |v: &serde_json::Value, key: &str| -> Option<String> {
        let s = spelling(v.get(key)?.as_str()?);
        (!s.is_empty()).then_some(s)
    };
    let only = |v: &serde_json::Value, keys: &[&str]| {
        v.as_object()
            .is_some_and(|o| o.keys().all(|k| keys.contains(&k.as_str())))
    };
    let mut links = Links::default();
    let Some(list) = history.top_field(LINKS).and_then(|v| v.as_array()) else {
        return links;
    };
    for link in list {
        let Some(to) = link.get("as") else {
            continue;
        };
        let (Some(from_artist), Some(to_artist)) = (text(link, "artist"), text(to, "artist"))
        else {
            continue;
        };
        if only(link, &["artist", "as"]) && only(to, &["artist"]) {
            links.artists.insert(from_artist, to_artist);
        } else if only(link, &["title", "artist", "as"])
            && only(to, &["title", "artist"])
            && let (Some(from_title), Some(to_title)) = (text(link, "title"), text(to, "title"))
        {
            links
                .songs
                .insert((from_title, from_artist), (to_title, to_artist));
        }
    }
    links
}

/// The artist links in `sameAs` (`{ "artist", "as": { "artist" } }`), as written: (the name in the history, the
/// library's name). Albums use them too: a name written in another script joins the library artist's albums. Links
/// with other keys or an empty name are passed over, as for matching.
pub fn artist_links(history: &Listening) -> Vec<(String, String)> {
    let name = |v: &serde_json::Value| {
        let o = v.as_object()?;
        let s = o.get("artist")?.as_str()?;
        (!spelling(s).is_empty()).then(|| s.to_owned())
    };
    let Some(list) = history.top_field(LINKS).and_then(|v| v.as_array()) else {
        return Vec::new();
    };
    list.iter()
        .filter_map(|link| {
            let to = link.get("as")?;
            let only = |v: &serde_json::Value, keys: &[&str]| {
                v.as_object()
                    .is_some_and(|o| o.keys().all(|k| keys.contains(&k.as_str())))
            };
            (only(link, &["artist", "as"]) && only(to, &["artist"]))
                .then(|| Some((name(link)?, name(to)?)))
                .flatten()
        })
        .collect()
}

/// Marks that tell names apart when whole names are compared: they join or split credits ("River & Stone" is not
/// "River Stone", "North+" is not "North Plus", "North-X-West" is not "North x West") or change a note ("C#" is not
/// "C").
const MARKS: &[char] = &['&', ',', '/', '+', ';', '-', '#', '\u{266d}', '\u{266f}'];
/// Marks a title keeps even where featured artists and punctuation fold away: "Prelude in C#" is not "Prelude in C".
const NOTE_MARKS: &[char] = &['#', '\u{266d}', '\u{266f}'];

/// A name as written, for comparing whole names: `normalize_text`, but each of `MARKS` stays, as a word of its own
/// whatever the spacing around it ("River&Stone" is "River & Stone").
fn spelling(s: &str) -> String {
    fold(s, MARKS)
}

/// Lower case, common accents folded, punctuation and repeated spaces collapsed.
fn normalize_text(s: &str) -> String {
    fold(s, &[])
}

/// `normalize_text`, keeping each of `marks` as a word of its own. A sharp sign is "#".
fn fold(s: &str, marks: &[char]) -> String {
    // An ordinary name made of words separated by single spaces needs only
    // case folding, whichever punctuation the caller wants to retain.
    if s.is_ascii() && simple_words(s) {
        return s.to_ascii_lowercase();
    }
    let mut out = String::with_capacity(s.len());
    let mut space = false;
    for c in s.chars().flat_map(char::to_lowercase) {
        let folded = match c {
            'à'..='å' => "a",
            'ç' => "c",
            'è'..='ë' => "e",
            'ì'..='ï' => "i",
            'ñ' => "n",
            'ò'..='ö' | 'ø' => "o",
            'ù'..='ü' => "u",
            'ý' | 'ÿ' => "y",
            'ß' => "ss",
            '\'' | '’' => continue,
            // Japanese voicing marks change a kana (カ, ガ): kept, unlike accents, which fold.
            '\u{3099}' | '\u{309a}' => {
                out.push(c);
                space = false;
                continue;
            }
            _ => "",
        };
        let c = match c {
            '\u{2010}'..='\u{2015}' | '\u{2212}' if marks.contains(&'-') => '-',
            c => c,
        };
        if marks.contains(&c) {
            if !space && !out.is_empty() {
                out.push(' ');
            }
            out.push(if c == '\u{266f}' { '#' } else { c });
            out.push(' ');
            space = true;
        } else if !folded.is_empty() {
            out.push_str(folded);
            space = false;
        } else if c.is_alphanumeric() {
            out.push(c);
            space = false;
        } else if !space && !out.is_empty() {
            out.push(' ');
            space = true;
        }
    }
    out.truncate(out.trim_end().len());
    out
}

fn simple_words(text: &str) -> bool {
    let mut space = true;
    for b in text.bytes() {
        match b {
            b' ' if !space => space = true,
            b'0'..=b'9' | b'A'..=b'Z' | b'a'..=b'z' => space = false,
            _ => return false,
        }
    }
    !space
}

/// A title without its featured artists and remaster notes. Live, remix and edit marks stay: other recordings. So do
/// sharps and flats.
pub fn normalize_title(s: &str) -> String {
    let mut text = s.to_lowercase();
    while let Some(cut) = removable_group(&text, true) {
        text.replace_range(cut.0..cut.1, " ");
    }
    fold(&strip_remaster_suffix(&text), NOTE_MARKS)
}

/// A title as written without its remaster notes ("Home (feat. Cora) - 2011 Remaster" is "Home (feat. Cora)").
fn without_remaster(s: &str) -> String {
    let mut text = s.to_lowercase();
    while let Some(cut) = removable_group(&text, false) {
        text.replace_range(cut.0..cut.1, " ");
    }
    strip_remaster_suffix(&text).to_string()
}

fn strip_remaster_suffix(text: &str) -> &str {
    match text.rfind(" - ") {
        Some(dash) if is_remaster_note(&text[dash + 3..]) => &text[..dash],
        _ => text,
    }
}

/// The guest a "(feat. …)" or "(with …)" group names, normalized; "" when there is none.
fn guest(title: &str) -> String {
    let text = title.to_lowercase();
    for (start, open) in text.char_indices().filter(|(_, c)| matches!(c, '(' | '[')) {
        let close = if open == '(' { ')' } else { ']' };
        let Some(len) = text[start..].find(close) else {
            continue;
        };
        let inner = text[start + 1..start + len].trim();
        if let Some(names) = CREDITS.iter().find_map(|p| inner.strip_prefix(p)) {
            let mut guests: Vec<String> = names
                .split([',', '&'])
                .flat_map(|n| n.split(" and "))
                .map(normalize_text)
                .filter(|n| !n.is_empty())
                .collect();
            guests.sort();
            return guests.join(" & ");
        }
    }
    String::new()
}

/// "2011 Remaster", "Remastered Version", "The Digital Remaster 2009": only these words, so "Live, Remastered" stays.
fn is_remaster_note(note: &str) -> bool {
    let mut words = note
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty());
    let mut remaster = false;
    let ok = words.all(|w| match w {
        "remaster" | "remastered" => {
            remaster = true;
            true
        }
        "version" | "edition" | "digital" | "the" => true,
        _ => w.len() == 4 && w.bytes().all(|b| b.is_ascii_digit()),
    });
    ok && remaster
}

/// How a featured-artist group begins.
const CREDITS: &[&str] = &["feat.", "feat ", "ft.", "ft ", "featuring ", "with "];

/// Words that make a recording another one: a credit group holding one stays in the title.
const VERSION_WORDS: &[&str] = &[
    "acapella",
    "acoustic",
    "demo",
    "dub",
    "edit",
    "extended",
    "instrumental",
    "karaoke",
    "live",
    "mix",
    "orchestral",
    "remix",
    "reprise",
    "unplugged",
    "version",
];

/// The byte range of the first bracketed group that is a remaster note, or (with `credits`) a featured artist.
fn removable_group(text: &str, credits: bool) -> Option<(usize, usize)> {
    for (start, open) in text.char_indices().filter(|(_, c)| matches!(c, '(' | '[')) {
        let close = if open == '(' { ')' } else { ']' };
        let Some(len) = text[start..].find(close) else {
            continue;
        };
        let inner = text[start + 1..start + len].trim();
        let credit = credits && CREDITS.iter().any(|p| inner.starts_with(p));
        // "(feat. Ena - Live)", "(with Ena, Remix)", "(feat. Ena—Reprise)": a version mark, or anything after a long
        // dash or a slash, keeps the group: it's another recording.
        let version = inner
            .split(|c: char| !c.is_alphanumeric())
            .any(|w| VERSION_WORDS.contains(&w))
                        || inner.contains(['\u{2013}', '\u{2014}', '/'])
            || inner.contains(" - ")
            // "(feat. Ben, Take 2)", "(feat. Ben, alternate take)": after a comma, "take" names a take, not a guest.
            || inner.split_once(',').is_some_and(|(_, rest)| {
                rest.split(|c: char| !c.is_alphanumeric())
                    .any(|w| matches!(w, "take" | "alternate"))
            });
        if (credit && !version) || is_remaster_note(inner) {
            return Some((start, start + len + 1));
        }
    }
    None
}

/// The first credited artist, normalized: the part before `, `, ` & `, ` feat. `, ` ft. ` or ` x `. A name with
/// such a mark inside it ("Glass/House", "North+") stays whole.
pub fn main_artist(s: &str) -> String {
    let lower = s.to_lowercase();
    let end = [", ", " & ", " feat. ", " ft. ", " x "]
        .iter()
        .filter_map(|sep| lower.find(sep))
        .min()
        .unwrap_or(lower.len());
    normalize_text(&lower[..end])
}

/// The first of two or more names a credit joins, normalized: "north" for "North, West", "North & West", "North
/// feat. West" or "North/West"; "" for one artist alone, and for a mark with nothing on one side ("North+", "&Nova").
fn lead_artist(s: &str) -> String {
    let lower = s.to_lowercase();
    let cut = [
        ",", "&", "/", ";", "+", " feat. ", " feat ", " ft. ", " x ", " with ",
    ]
    .iter()
    .filter_map(|sep| lower.find(sep).map(|at| (at, sep.len())))
    .min();
    match cut {
        Some((at, len)) => {
            let (first, rest) = (
                normalize_text(&lower[..at]),
                normalize_text(&lower[at + len..]),
            );
            if first.is_empty() || rest.is_empty() {
                String::new()
            } else {
                first
            }
        }
        None => String::new(),
    }
}
