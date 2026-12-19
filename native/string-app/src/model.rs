use serde_json::Value;
use std::{
    cmp::Reverse,
    collections::{HashMap, HashSet},
    path::Path,
    sync::Arc,
};
use string_core::{
    library::{Library, Track},
    queue::{Catalog, Group, SongId},
    state::State,
};
use windows::Win32::Globalization::{NormalizationKD, NormalizeString};

mod collation;
mod songs;
pub use songs::Songs;
pub type Ids = Arc<[SongId]>;
#[cfg(test)]
mod album_tests;
#[cfg(test)]
mod order_tests;
pub fn norm(s: &str) -> String {
    if s.is_ascii() {
        let mut result = String::with_capacity(s.len());
        append_ascii(&mut result, s);
        return result;
    }
    // Windows decomposes search text as UTF-16. Keep both temporary
    // buffers local for ordinary names. Longer tags use the same sizes
    // as before, with no limit on characters or decomposition length.
    const SHORT: usize = 256;
    let mut input = [0u16; SHORT];
    let long_input: Vec<_>;
    let src: &[u16] = if s.len() <= input.len() {
        // There are at most as many UTF-16 units as UTF-8 bytes.
        let mut len = 0;
        for unit in s.encode_utf16() {
            input[len] = unit;
            len += 1;
        }
        &input[..len]
    } else {
        long_input = s.encode_utf16().collect();
        &long_input
    };
    let estimate = unsafe { NormalizeString(NormalizationKD, src, None) }.unsigned_abs() as usize;
    let mut output = [0u16; SHORT * 3];
    let mut long_output;
    let dst: &mut [u16] = if estimate <= output.len() {
        &mut output[..estimate]
    } else {
        long_output = vec![0; estimate];
        &mut long_output
    };
    let written = unsafe { NormalizeString(NormalizationKD, src, Some(dst)) };
    let units = &dst[..written.max(0) as usize];
    // Final sigma depends on surrounding letters. Keep whole-string
    // lowercasing there and the original fallback if Windows declined.
    if written <= 0 || units.contains(&('Σ' as u16)) {
        let mut text = if written > 0 {
            String::from_utf16_lossy(units)
        } else {
            s.to_owned()
        };
        text.retain(|c| !('\u{0300}'..='\u{036f}').contains(&c));
        let lower = text.to_lowercase();
        let mut result = String::with_capacity(lower.len());
        for word in lower.split_whitespace() {
            if !result.is_empty() {
                result.push(' ');
            }
            result.push_str(word);
        }
        return result;
    }
    // Decode, strip combining marks, fold case and collapse spaces
    // directly into the final string.
    let mut result = String::with_capacity(s.len());
    let mut space = false;
    for c in char::decode_utf16(units.iter().copied()) {
        let c = c.unwrap_or(char::REPLACEMENT_CHARACTER);
        if ('\u{0300}'..='\u{036f}').contains(&c) {
            continue;
        }
        if c.is_whitespace() {
            space = !result.is_empty();
            continue;
        }
        if space {
            result.push(' ');
            space = false;
        }
        if c.is_ascii() {
            result.push(c.to_ascii_lowercase());
        } else {
            result.extend(c.to_lowercase());
        }
    }
    result
}
/// Append one ASCII field, including the single separator between non-empty
/// fields. Match split_whitespace (including vertical tab) without allocating
/// a lowercase copy and a list of words for each tag.
fn append_ascii(out: &mut String, field: &str) {
    debug_assert!(field.is_ascii());
    let mut space = !out.is_empty();
    for byte in field.bytes() {
        if matches!(byte, b' ' | b'\t'..=b'\r') {
            space = !out.is_empty();
        } else {
            if space {
                out.push(' ');
                space = false;
            }
            out.push(byte.to_ascii_lowercase() as char);
        }
    }
}

/// The title already occurs at the start of the search text. Keep its boundary
/// so ranking broad searches needn't normalize thousands of titles again.
fn search_text(fields: [&str; 6]) -> (Box<str>, u32) {
    let (text, title_len) = if fields.iter().all(|s| s.is_ascii()) {
        let mut text = String::with_capacity(fields.iter().map(|s| s.len()).sum::<usize>() + 5);
        append_ascii(&mut text, fields[0]);
        let len = text.len();
        for field in &fields[1..] {
            append_ascii(&mut text, field);
        }
        (text, len)
    } else {
        // Keep whole-string Unicode normalization. If context changes the
        // title, use the original ranking path for this particular song.
        let text = norm(&fields.join(" "));
        let title = norm(fields[0]);
        let len = if text.starts_with(&title) {
            title.len()
        } else {
            usize::MAX
        };
        (text, len)
    };
    (
        text.into_boxed_str(),
        u32::try_from(title_len).unwrap_or(u32::MAX),
    )
}
fn filename_title(name: &str) -> String {
    let mut s = Path::new(name)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or(name)
        .trim();
    if let Some((rest, end)) = s.rsplit_once(['[', '('])
        && let Some(id) = end.strip_suffix([']', ')'])
        && ((id.len() == 11
            && id
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'-'))
            || (id.len() >= 6 && id.bytes().all(|c| c.is_ascii_digit())))
    {
        s = rest.trim_end();
    }
    if s.ends_with(')')
        && let Some((rest, d)) = s.rsplit_once('(')
        && d.len() == 2
        && d.as_bytes()[0].is_ascii_digit()
    {
        s = rest.trim_end();
    }
    let digits = s.bytes().take_while(u8::is_ascii_digit).count();
    if (1..=3).contains(&digits) {
        let tail = s[digits..].trim_start();
        if let Some(rest) = tail.strip_prefix(['-', '.', ')', '_'])
            && rest.starts_with(char::is_whitespace)
            && !rest.trim().is_empty()
        {
            s = rest.trim();
        }
    }
    let title = s
        .replace('_', " ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    if title.is_empty() {
        name.to_owned()
    } else {
        title
    }
}

fn filename_number(name: &str) -> u32 {
    let js_space = |c: char| c == '\u{feff}' || (c.is_whitespace() && c != '\u{85}');
    let name = name.trim_start_matches(js_space);
    let digits = name.bytes().take_while(u8::is_ascii_digit).count();
    if !(1..=3).contains(&digits) {
        return 0;
    }
    let tail = &name[digits..];
    let rest = tail.trim_start_matches(js_space);
    // The separator can be a literal space or punctuation after optional whitespace.
    if tail[..tail.len() - rest.len()].contains(' ') || rest.starts_with(['-', '.', ')', '_']) {
        name[..digits].parse().unwrap_or(0)
    } else {
        0
    }
}
// Most songs have neither a picked picture nor a legacy byte range. Keep
// these together off the common path, including the case that has both.
#[derive(Clone, Debug, Hash, PartialEq, Eq)]
pub struct PictureDetails {
    file: Box<str>,
    offset: Option<(u64, u64)>,
}

#[derive(Clone, Debug, Default, Hash, PartialEq, Eq)]
pub struct CoverSource {
    pub details: Option<Box<PictureDetails>>,
    pub embedded: Arc<str>,
    pub fallback: Arc<str>,
    pub seed: Arc<str>,
    pub revision: i64,
}

impl CoverSource {
    pub fn details(file: &str, offset: Option<(u64, u64)>) -> Option<Box<PictureDetails>> {
        (!file.is_empty() || offset.is_some()).then(|| {
            Box::new(PictureDetails {
                file: file.into(),
                offset,
            })
        })
    }
    pub fn file(&self) -> &str {
        self.details.as_ref().map_or("", |d| &d.file)
    }
    pub fn offset(&self) -> Option<(u64, u64)> {
        self.details.as_ref().and_then(|d| d.offset)
    }
    pub fn has_image(&self) -> bool {
        !self.embedded.is_empty() || !self.fallback.is_empty() || !self.file().is_empty()
    }
}
#[derive(Clone, Debug)]
pub struct Song {
    pub id: SongId,
    pub path: Arc<str>,
    pub title: Arc<str>,
    pub artist: Arc<str>,
    pub album: Arc<str>,
    pub artist_key: Arc<str>,
    pub album_key: Arc<str>,
    pub duration: f64,
    pub year: u32,
    pub format: Arc<str>,
    pub added: i64,
    pub cover: Arc<CoverSource>,
    /// The genre tag: Edit info's if set, else the file's own (raw; `genres::song_genres` makes genres of it).
    pub genre: Arc<str>,
    /// `genre` is what the person typed in Edit info (kept as it is), not the file's own tag.
    pub genre_edited: bool,
    pub number: u32,
    pub disc: u32,
    search: Box<str>,
    search_title_len: u32,
    // Zero for hidden songs, usually one. Preserve repeated IDs in old caches.
    visible_copies: u32,
    title_rank: u32,
    artist_rank: u32,
    album_rank: u32,
    pub(crate) library_index: usize,
}
impl Song {
    fn track_order(&self) -> u32 {
        if self.number == 0 { 999 } else { self.number }
    }
    pub fn matches_terms(&self, terms: &[&str]) -> bool {
        terms.iter().all(|&term| self.search.contains(term))
    }
    pub(crate) fn normalized_title(&self) -> std::borrow::Cow<'_, str> {
        if self.search_title_len == u32::MAX {
            std::borrow::Cow::Owned(norm(&self.title))
        } else {
            std::borrow::Cow::Borrowed(&self.search[..self.search_title_len as usize])
        }
    }
    /// For one word a single search of the whole row also tells us
    /// whether the first occurrence was in the title.
    fn match_rank(&self, q: &str, terms: &[&str]) -> Option<u8> {
        if let [word] = terms
            && self.search_title_len != u32::MAX
        {
            let at = self.search.find(*word)?;
            let title_len = self.search_title_len as usize;
            if at + word.len() <= title_len {
                return Some(if at != 0 {
                    2
                } else if title_len == word.len() {
                    0
                } else {
                    1
                });
            }
        } else {
            if !self.matches_terms(terms) {
                return None;
            }
            let title = self.normalized_title();
            if title == q {
                return Some(0);
            }
            if title.starts_with(q) {
                return Some(1);
            }
            if title.contains(q) {
                return Some(2);
            }
        }
        Some(if self.artist_key.contains(q) { 3 } else { 4 })
    }
    #[cfg(test)]
    pub fn matches(&self, normalized_terms: &str) -> bool {
        normalized_terms
            .split_whitespace()
            .all(|term| self.search.contains(term))
    }
    pub fn lyrics_song(&self) -> string_lyrics::Song<'_> {
        string_lyrics::Song {
            id: &self.id,
            path: Path::new(&*self.path),
            title: &self.title,
            artist: &self.artist,
            album: &self.album,
            duration: self.duration,
        }
    }
    pub fn artist_name(&self) -> &str {
        if self.artist.is_empty() {
            "Unknown artist"
        } else {
            &self.artist
        }
    }
}
#[derive(Default)]
pub struct Models {
    pub by_id: Arc<Songs>,
    pub catalog: Catalog,
    pub songs: Ids,
    pub liked: Ids,
    /// In the order the sidebar shows them: outside any category first, then category by category.
    pub playlists: Vec<Playlist>,
    pub playlist_cats: Vec<crate::playlist_tree::Cat>,
    /// Includes folds, which deliberately leave the song selection intact.
    pub playlist_revision: u64,
    /// Changes when rebuilding playlists or the library, but not on a like,
    /// sort or sidebar fold. An open playlist can keep its rows and drag.
    pub playlist_content_revision: u64,
    pub duration: f64,
    pub recent_songs: Vec<SongId>,
    pub album_info: HashMap<Arc<str>, AlbumInfo>,
    /// New on a catalog rebuild or album sort. Playlist edits and likes
    /// do not affect album or artist cards.
    pub album_revision: u64,
    /// The catalog changes on rebuild. Sorting Songs changes only the
    /// displayed order. Neither is affected by likes or playlist edits.
    pub(crate) catalog_revision: u64,
    pub(crate) song_order_revision: u64,
    title_order: Ids,
    // Compact indices into this snapshot only. They follow the visible
    // order, including repeated IDs, but never replace persistent paths.
    title_rows: Arc<[u32]>,
    display_rows: Arc<[u32]>,
    /// Where a song without an artist or album sorts.
    missing_rank: u32,
}

/// A worker can walk the visible songs in their exact sort order, including
/// duplicates. Keep the row numbers together with the catalog they index.
pub(crate) struct VisibleSongs {
    catalog: Arc<Songs>,
    rows: Arc<[u32]>,
    newly_hidden: HashSet<u32>,
}

impl VisibleSongs {
    pub fn iter(&self) -> impl Iterator<Item = &Song> {
        self.rows
            .iter()
            .filter(|row| !self.newly_hidden.contains(*row))
            .map(|&i| self.catalog.at(i))
    }

    pub fn get(&self, id: &str) -> Option<&Song> {
        let row = self.catalog.row(id)? as u32;
        let song = self.catalog.at(row);
        (song.visible_copies != 0 && !self.newly_hidden.contains(&row)).then_some(song)
    }
}

impl Models {
    /// The displayed Songs list, in order, including any repeated IDs.
    pub(crate) fn ordered_songs(&self) -> impl Iterator<Item = &Song> {
        self.display_rows.iter().map(|&row| self.by_id.at(row))
    }

    pub(crate) fn visible_songs(&self, state: &State) -> VisibleSongs {
        // The catalog already excludes songs hidden at the last rebuild.
        // Keep any newer hides for both ordered iteration and seed lookup.
        let mut newly_hidden = HashSet::new();
        if let Some(map) = state.fields.get("hidden").and_then(Value::as_object) {
            for id in map.keys() {
                if let Some(row) = self.by_id.row(id)
                    && self.by_id.at(row as u32).visible_copies != 0
                    && state.hidden(id)
                {
                    newly_hidden.insert(row as u32);
                }
            }
        }
        VisibleSongs {
            catalog: self.by_id.clone(),
            rows: self.display_rows.clone(),
            newly_hidden,
        }
    }
}

pub struct AlbumInfo {
    pub artist: Arc<str>,
    pub artist_key: Arc<str>,
    pub year: u32,
    pub added: i64,
    pub duration: f64,
    pub first: usize,
    name_rank: u32,
    artist_rank: u32,
}

impl AlbumInfo {
    // The library's first credit wins a tie. Read it before sorting the tracks on the album.
    fn from_group(
        rows: &[u32],
        songs: &Songs,
        lib: &Library,
        state: &State,
        labels: &mut Names,
    ) -> Self {
        let first = songs.at(rows[0]).library_index;
        // Most albums have a single credit. Allocate a vote table only
        // for additional names, preserving the first library row for ties.
        let mut lead = None;
        let mut others = HashMap::new();
        let mut year = 0;
        let mut added = 0;
        let mut duration = 0.;
        let edits = state.fields.get("edits");
        for &row in rows {
            let song = songs.at(row);
            let original = &lib.tracks[song.library_index].tags.album_artist;
            let edited = edits
                .and_then(|e| e[song.id.as_str()]["artist"].as_str())
                .is_some_and(|a| !a.is_empty());
            let credit = if edited || original.is_empty() {
                &song.artist
            } else {
                original
            };
            if !credit.is_empty() {
                let start = (0usize, Reverse(song.library_index));
                let (name, count) = lead.get_or_insert((credit, start));
                if *name == credit {
                    count.0 += 1;
                } else {
                    others.entry(credit).or_insert(start).0 += 1;
                }
            }
            year = year.max(song.year);
            added = added.max(song.added);
            duration += song.duration;
        }
        let various = others.len() >= 2 && lib.tracks[first].tags.album_artist.is_empty();
        let primary = lead
            .into_iter()
            .chain(others)
            .max_by_key(|(_, votes)| *votes)
            .map(|(name, _)| name);
        let artist = if various {
            labels.share("Various artists")
        } else {
            primary
                .cloned()
                .unwrap_or_else(|| labels.share("Unknown artist"))
        };
        let first_song = songs.at(rows[0]);
        let artist_key = match primary {
            Some(name) if name == &first_song.artist => first_song.artist_key.clone(),
            Some(name) => labels.share(&norm(name)),
            None => labels.share(""),
        };
        Self {
            artist,
            artist_key,
            year,
            added,
            duration,
            first,
            name_rank: 0,
            artist_rank: 0,
        }
    }
}

pub struct Playlist {
    pub id: String,
    pub name: String,
    pub ids: Ids,
    /// Includes entries that are currently missing from the library.
    pub entries: usize,
    /// Its category's place in `Models::playlist_cats`.
    pub cat: Option<usize>,
    /// The picture chosen for it, when it has one (`playlist_art`).
    pub pic: Option<Arc<CoverSource>>,
}
// Only lives for one build. Old snapshots keep the text they still show,
// without retaining the table, or any other song, across scans.
#[derive(Default)]
struct Names(HashSet<Arc<str>>);

impl Names {
    fn share(&mut self, name: &str) -> Arc<str> {
        if let Some(shared) = self.0.get(name) {
            return shared.clone();
        }
        let shared: Arc<str> = name.into();
        self.0.insert(shared.clone());
        shared
    }
}

fn make(t: &Track, state: &State, library_index: usize, names: &mut Names) -> Song {
    let id = t.id();
    let e = state
        .fields
        .get("edits")
        .and_then(|v| v.get(&id))
        .unwrap_or(&Value::Null);
    fn tag<'a>(e: &'a Value, k: &str, default: &'a str) -> &'a str {
        e[k].as_str().filter(|s| !s.is_empty()).unwrap_or(default)
    }
    let (dir, raw_name) = t.path.rsplit_once(['\\', '/']).unwrap_or(("", &t.path));
    let title = match e["title"].as_str().filter(|s| !s.is_empty()) {
        Some(value) => Arc::from(value),
        None if t.tags.title.is_empty() => filename_title(raw_name).into(),
        None => t.tags.title.clone(),
    };
    // The scanner and cache reader already share equal tags. Only edited
    // labels need a fresh lookup, preserving their exact spelling.
    let mut label = |key: &str, saved: &Arc<str>| {
        if let Some(value) = e[key].as_str().filter(|s| !s.is_empty()) {
            names.share(value)
        } else {
            saved.clone()
        }
    };
    let artist = label("artist", &t.tags.artist);
    let album = label("album", &t.tags.album);
    let genre = label("genre", &t.tags.genre);
    let genre_edited = e["genre"].as_str().is_some_and(|g| !g.trim().is_empty());
    let artist_key = names.share(&norm(&artist));
    let album_key = if album.is_empty() {
        String::new()
    } else {
        format!(
            "{}\u{1}{}",
            norm(&album),
            norm(if e["album"].as_str().is_some_and(|s| !s.is_empty()) {
                &artist
            } else if t.tags.album_artist.is_empty() {
                dir
            } else {
                &t.tags.album_artist
            })
        )
    };
    let album_key = names.share(&album_key);
    let (search, search_title_len) = search_text([
        &title,
        &artist,
        &album,
        &t.tags.album_artist,
        &genre,
        raw_name,
    ]);
    let path = Arc::clone(&t.path);
    let cover = Arc::new(CoverSource {
        details: CoverSource::details(tag(e, "art", ""), t.art.offset()),
        embedded: if t.art.embedded() {
            path.clone()
        } else {
            Arc::default()
        },
        fallback: t.cover.clone(),
        seed: if album_key.is_empty() {
            Arc::from(id.as_str())
        } else {
            album_key.clone()
        },
        revision: t.mtime,
    });
    Song {
        id: id.into(),
        path,
        title,
        artist,
        album,
        artist_key,
        album_key,
        search,
        search_title_len,
        visible_copies: 0,
        title_rank: 0,
        artist_rank: 0,
        album_rank: 0,
        cover,
        genre,
        genre_edited,
        year: t.tags.year,
        duration: t.tags.duration,
        format: names.share(&t.tags.format.to_uppercase()),
        added: t.added.unwrap_or(0),
        number: if t.tags.track == 0 {
            filename_number(raw_name)
        } else {
            t.tags.track
        },
        disc: t.tags.disc,
        library_index,
    }
}
/// The first credited artist, normalized: the part before `, `, ` & `, ` feat. `, ` ft. ` or ` x `.
fn lead_artist(artist: &str) -> String {
    let lower = artist.to_lowercase();
    let end = [", ", " & ", " feat. ", " ft. ", " x "]
        .iter()
        .filter_map(|sep| lower.find(sep))
        .min()
        .unwrap_or(lower.len());
    norm(&lower[..end])
}

/// Artist names the person linked by hand (the Spotify history's `sameAs`): a name written in another script counts
/// as the library artist's when albums join. Song and artist names stay as written.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ArtistLinks(HashMap<String, String>);
impl ArtistLinks {
    /// (a name, the library's name) pairs, as written. Empty names are passed over.
    pub fn new(pairs: impl IntoIterator<Item = (String, String)>) -> Self {
        Self(
            pairs
                .into_iter()
                .map(|(from, to)| (norm(&from), lead_artist(&to)))
                .filter(|(from, to)| !from.is_empty() && !to.is_empty())
                .collect(),
        )
    }
    /// A credit's lead artist, under the name a link for the whole credit or for its lead gives it.
    fn lead(&self, credit: &str) -> String {
        if self.0.is_empty() {
            return lead_artist(credit);
        }
        if let Some(to) = self.0.get(&norm(credit)) {
            return to.clone();
        }
        let lead = lead_artist(credit);
        self.0.get(&lead).cloned().unwrap_or(lead)
    }
}

/// A title or album name before a spaced dash and without bracketed notes, normalized: "Ember - From \"Night
/// Road\"" and "Ember (Slowed)" are both "ember".
fn bare_name(s: &str) -> String {
    let text = norm(s);
    let end = [" - ", " \u{2013} ", " \u{2014} "]
        .iter()
        .filter_map(|dash| text.find(dash))
        .min()
        .unwrap_or(text.len());
    let mut out = String::with_capacity(end);
    let mut depth = 0u32;
    for c in text[..end].chars() {
        match c {
            '(' | '[' => depth += 1,
            ')' | ']' => depth = depth.saturating_sub(1),
            _ if depth == 0 => out.push(c),
            _ => {}
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// How a song's own album key was made. A joined album takes the first kind's key its songs have.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum KeyKind {
    AlbumArtist,
    Folder,
    Edited,
    Single,
}

fn root(up: &mut [usize], mut i: usize) -> usize {
    while up[i] != i {
        up[i] = up[up[i]];
        i = up[i];
    }
    i
}

fn union(up: &mut [usize], a: usize, b: usize) {
    let (a, b) = (root(up, a), root(up, b));
    if a != b {
        up[b] = a;
    }
}

/// Songs of one album name are one album when they share an album artist or a lead artist (an album artist or a
/// song's own artist, under the name `links` gives it), or sit in one folder without an album artist. In a folder holding several albums, a song
/// named like its album ("Lantern" on "Lantern", "Ember - Slowed" on "Ember") is a single: it
/// joins only songs by its own lead artist. Each joined song's `album_key` becomes its album's; returns the keys
/// its songs had on their own, to the album's key, so saved shortcuts still open it.
fn join_albums(
    by_id: &mut Songs,
    shown: &[u32],
    lib: &Library,
    state: &State,
    links: &ArtistLinks,
    names: &mut Names,
) -> HashMap<String, String> {
    use std::borrow::Cow;

    struct Entry<'a> {
        song: &'a Song,
        name: Cow<'a, str>,
        key: Cow<'a, str>,
        kind: KeyKind,
        lead: Option<Arc<str>>,
    }
    fn folder(path: &str) -> &str {
        path.rsplit_once(['\\', '/']).map_or("", |(d, _)| d)
    }
    // Before joining, make() puts the normalized album first in its key.
    // Old or edited text can itself contain the separator. For ambiguous
    // keys use the full spelling, just as we did when constructing them.
    fn album_name(song: &Song) -> Cow<'_, str> {
        match song.album_key.split_once('\u{1}') {
            Some((name, rest)) if !rest.contains('\u{1}') => Cow::Borrowed(name),
            _ => Cow::Owned(norm(&song.album)),
        }
    }
    let edits = state.fields.get("edits");
    let mut leads = HashMap::<&str, Arc<str>>::new();
    let mut lead = |credit| {
        leads
            .entry(credit)
            .or_insert_with(|| Arc::from(links.lead(credit)))
            .clone()
    };
    let mut entries: Vec<Entry> = shown
        .iter()
        .filter_map(|&i| {
            let song = by_id.at(i);
            if song.album.is_empty() {
                return None;
            }
            let edited = edits
                .and_then(|e| e[song.id.as_str()]["album"].as_str())
                .is_some_and(|a| !a.is_empty());
            let kind = if edited {
                KeyKind::Edited
            } else if lib.tracks[song.library_index].tags.album_artist.is_empty() {
                KeyKind::Folder
            } else {
                KeyKind::AlbumArtist
            };
            Some(Entry {
                song,
                name: album_name(song),
                key: Cow::Borrowed(&song.album_key),
                kind,
                lead: (kind != KeyKind::AlbumArtist).then(|| lead(&song.artist)),
            })
        })
        .collect();
    // Album artists alone already have their final keys. They can only
    // claim a release that has a track without an album artist.
    if entries.iter().all(|e| e.kind == KeyKind::AlbumArtist) {
        return HashMap::new();
    }
    if entries.iter().any(|e| e.kind == KeyKind::Folder) {
        // A tagged track also counts when deciding if a folder is mixed.
        let mut folders = HashMap::<&str, (usize, bool)>::new();
        for (i, e) in entries.iter().enumerate() {
            let (first, mixed) = folders.entry(folder(&e.song.path)).or_insert((i, false));
            *mixed |= entries[*first].name != e.name;
        }
        for e in &mut entries {
            if e.kind == KeyKind::Folder
                && let Some(artist) = e.lead.as_deref().filter(|s| !s.is_empty())
                && folders[folder(&e.song.path)].1
            {
                let bare = bare_name(&e.song.title);
                if !bare.is_empty() && bare == bare_name(&e.song.album) {
                    e.key = Cow::Owned(format!("{}\u{1}{artist}", e.name));
                    e.kind = KeyKind::Single;
                }
            }
        }
    }
    let mut up: Vec<usize> = (0..entries.len()).collect();
    let mut by_key: HashMap<&str, usize> = HashMap::new();
    let mut by_lead: HashMap<(&str, &str), usize> = HashMap::new();
    for (i, e) in entries.iter().enumerate() {
        let j = *by_key.entry(&e.key).or_insert(i);
        union(&mut up, j, i);
        if let Some(artist) = e.lead.as_deref().filter(|s| !s.is_empty()) {
            let j = *by_lead.entry((&e.name, artist)).or_insert(i);
            union(&mut up, j, i);
        }
    }
    drop(by_key);
    // A song with an album artist joins songs without one whose lead artist is its album artist or, when no album of
    // that name is that artist's own, its own lead artist (a label's or a compilation's album). Claims are weighed
    // per group of songs without one (copies in one folder are one group already), and the group joins only when
    // every claim it has comes from one release: copies two releases would both claim never make them one.
    // Compare the original groups, before joining any of the claims.
    // Multiple songs on the same release are still a single claimant.
    #[derive(Default)]
    enum Claim {
        #[default]
        None,
        One(usize),
        Many,
    }
    impl Claim {
        fn offer(&mut self, release: usize) {
            match *self {
                Self::None => *self = Self::One(release),
                Self::One(first) if first != release => *self = Self::Many,
                _ => {}
            }
        }
    }
    if !by_lead.is_empty() && entries.iter().any(|e| e.kind == KeyKind::AlbumArtist) {
        let wanted: HashSet<&str> = by_lead.keys().map(|&(name, _)| name).collect();
        let mut claims: HashMap<usize, (Claim, Claim)> = HashMap::new();
        for (i, e) in entries.iter().enumerate() {
            if e.kind != KeyKind::AlbumArtist || !wanted.contains(e.name.as_ref()) {
                continue;
            }
            let tagged = &lib.tracks[e.song.library_index].tags.album_artist;
            let album_artist = lead(tagged);
            let artist = lead(&e.song.artist);
            let release = root(&mut up, i);
            if let Some(&j) = by_lead.get(&(e.name.as_ref(), &album_artist)) {
                claims.entry(root(&mut up, j)).or_default().0.offer(release);
            }
            if artist != album_artist
                && let Some(&j) = by_lead.get(&(e.name.as_ref(), &artist))
            {
                claims.entry(root(&mut up, j)).or_default().1.offer(release);
            }
        }
        for (group, (own, by)) in claims {
            let pick = match own {
                Claim::None => by,
                _ => own,
            };
            if let Claim::One(release) = pick {
                union(&mut up, group, release);
            }
        }
    }
    drop(by_lead);
    drop(leads);
    // Roots are indexes into entries. Remember only the winning row for
    // each group instead of copying every group's key into another map.
    let mut best: Vec<usize> = (0..entries.len()).collect();
    for (i, e) in entries.iter().enumerate() {
        let pick = &mut best[root(&mut up, i)];
        let prev = &entries[*pick];
        if (e.kind, &e.key) < (prev.kind, &prev.key) {
            *pick = i;
        }
    }
    let final_key = |group: usize| entries[best[group]].key.as_ref();
    // What each single's key was before it had one of its own (its folder's, as in 2.1.1).
    let single_was: Vec<(usize, String)> = entries
        .iter()
        .enumerate()
        .filter(|(_, e)| e.kind == KeyKind::Single)
        .map(|(i, e)| (i, e.song.album_key.to_string()))
        .collect();
    let mut aliases = HashMap::new();
    // Borrow paths and album keys during grouping. Only the songs that
    // actually change need to carry new keys back to the mutable catalog.
    let mut changes = Vec::new();
    for (i, e) in entries.iter().enumerate() {
        let key = final_key(root(&mut up, i));
        if e.key != key {
            aliases.insert(e.key.to_string(), key.to_owned());
        }
        if &*e.song.album_key != key {
            changes.push((e.song.id.clone(), names.share(key)));
        }
    }
    // That old key still opens the single, unless an album still has it, another key already leads elsewhere from
    // it, or singles of more than one album had it.
    let finals: std::collections::HashSet<&str> = if single_was.is_empty() {
        Default::default()
    } else {
        (0..entries.len())
            .filter(|&i| up[i] == i)
            .map(final_key)
            .collect()
    };
    let mut claimed: HashMap<String, Option<String>> = HashMap::new();
    for (i, was) in single_was {
        let now = final_key(root(&mut up, i));
        if was == now || finals.contains(was.as_str()) || aliases.contains_key(&was) {
            continue;
        }
        claimed
            .entry(was)
            .and_modify(|k| {
                if k.as_deref() != Some(now) {
                    *k = None
                }
            })
            .or_insert_with(|| Some(now.to_owned()));
    }
    aliases.extend(
        claimed
            .into_iter()
            .filter_map(|(was, now)| Some((was, now?))),
    );
    for (id, key) in changes {
        let song = by_id.get_mut(&id).expect("a shown song");
        Arc::make_mut(&mut song.cover).seed = key.clone();
        song.album_key = key;
    }
    aliases
}

impl Models {
    /// Artists are grouped by key, with the single uncredited group last.
    pub fn named_artists(&self) -> usize {
        let artists = &self.catalog.artists;
        artists.len() - usize::from(artists.last().is_some_and(|g| g.key.is_empty()))
    }

    pub fn build(lib: &Library, state: &State) -> Self {
        Self::build_linked(lib, state, &ArtistLinks::default())
    }
    /// `build`, joining albums across the artist names `links` makes one.
    pub fn build_linked(lib: &Library, state: &State, links: &ArtistLinks) -> Self {
        let mut by_id = Songs::with_capacity(lib.tracks.len());
        let mut names = Names::default();
        let mut catalog = lib.catalog_with_ids(state, |i, t| {
            let song = make(t, state, i, &mut names);
            let fields = (song.id.clone(), song.artist_key.clone());
            by_id.insert(song);
            fields
        });
        // Use row numbers while building this catalog. Looking up full
        // paths again for every group, credit and sort key is unnecessary.
        // Playlists, queues and the finished catalog still use SongIds.
        let mut title_rows = by_id.visible_rows(&catalog.songs);
        catalog.album_aliases = join_albums(&mut by_id, &title_rows, lib, state, links, &mut names);
        drop(names);
        let mut albums: HashMap<Arc<str>, Vec<u32>> = HashMap::new();
        let mut artists: HashMap<Arc<str>, Vec<u32>> = HashMap::new();
        let mut duration = 0.;
        for &row in title_rows.iter() {
            let s = by_id.at_mut(row);
            s.visible_copies += 1;
            duration += s.duration;
            if !s.album.is_empty() {
                albums.entry(s.album_key.clone()).or_default().push(row);
            }
            // Also group uncredited songs under "Unknown artist".
            artists.entry(s.artist_key.clone()).or_default().push(row);
        }
        let mut names = Names::default();
        let mut album_info: HashMap<_, _> = albums
            .iter()
            .map(|(key, rows)| {
                (
                    key.clone(),
                    AlbumInfo::from_group(rows, &by_id, lib, state, &mut names),
                )
            })
            .collect();
        drop(names);
        let ranks = collation::ranks(
            by_id
                .values()
                .flat_map(|s| [s.title.as_ref(), s.artist.as_ref(), s.album.as_ref()])
                .chain(album_info.values().map(|a| a.artist.as_ref()))
                .chain(["Unknown artist", "\u{ffff}"]),
        );
        let (unknown_rank, missing_rank) = (ranks["Unknown artist"], ranks["\u{ffff}"]);
        let song_ranks: Vec<_> = by_id
            .values()
            .map(|s| {
                [s.title.as_ref(), s.artist.as_ref(), s.album.as_ref()].map(|text| ranks[text])
            })
            .collect();
        let album_ranks: Vec<_> = albums
            .iter()
            .map(|(key, rows)| {
                (
                    ranks[by_id.at(rows[0]).album.as_ref()],
                    ranks[album_info[key].artist.as_ref()],
                )
            })
            .collect();
        drop(ranks);
        for (s, [title, artist, album]) in by_id.values_mut().zip(song_ranks) {
            (s.title_rank, s.artist_rank, s.album_rank) = (title, artist, album);
        }
        for (key, (name, artist)) in albums.keys().zip(album_ranks) {
            let info = album_info.get_mut(key).expect("a shown album");
            (info.name_rank, info.artist_rank) = (name, artist);
        }
        // The first library credit names a group before its tracks are sorted.
        let mut artists: Vec<_> = artists.into_iter().collect();
        artists.sort_by_cached_key(|(key, rows)| {
            let s = by_id.at(rows[0]);
            let name = if s.artist.is_empty() {
                unknown_rank
            } else {
                s.artist_rank
            };
            (key.is_empty(), name, s.library_index)
        });
        let group = |key: Arc<str>,
                     mut rows: Vec<u32>,
                     name: Arc<str>,
                     order: fn(&Song) -> (u32, u32, u32)| {
            rows.sort_by_cached_key(|&i| order(by_id.at(i)));
            Group {
                key,
                name,
                ids: rows.into_iter().map(|i| by_id.at(i).id.clone()).collect(),
            }
        };
        catalog.albums = albums
            .into_iter()
            .map(|(key, rows)| {
                let name = by_id.at(rows[0]).album.clone();
                group(key, rows, name, |s| (s.disc, s.track_order(), s.title_rank))
            })
            .collect();
        catalog.artists = artists
            .into_iter()
            .map(|(key, rows)| {
                let first = by_id.at(rows[0]);
                let name = if first.artist.is_empty() {
                    Arc::from(first.artist_name())
                } else {
                    first.artist.clone()
                };
                group(key, rows, name, |s| {
                    (s.album_rank, s.track_order(), s.title_rank)
                })
            })
            .collect();
        Arc::make_mut(&mut title_rows).sort_by_cached_key(|&i| {
            let s = by_id.at(i);
            (s.title_rank, s.artist_rank)
        });
        for (id, &row) in Arc::make_mut(&mut catalog.songs)
            .iter_mut()
            .zip(title_rows.iter())
        {
            *id = by_id.at(row).id.clone();
        }
        // Pick just the fourteen newest. The position in title order breaks
        // ties exactly as the previous stable sort did.
        let mut recent: Vec<_> = title_rows
            .iter()
            .enumerate()
            .map(|(i, &row)| (Reverse(by_id.at(row).added), i))
            .collect();
        if recent.len() > 14 {
            recent.select_nth_unstable(14);
            recent.truncate(14);
        }
        recent.sort_unstable();
        let recent_songs = recent
            .into_iter()
            .map(|(_, i)| catalog.songs[i].clone())
            .collect();
        let title_order = catalog.songs.clone();
        let mut m = Self {
            by_id: Arc::new(by_id),
            catalog,
            title_order,
            title_rows,
            missing_rank,
            duration,
            recent_songs,
            album_info,
            ..Default::default()
        };
        m.sort_albums(state);
        m.sort_songs(state);
        m.catalog_revision = m.song_order_revision;
        m.refresh_lists(state);
        m
    }
    pub fn sort_albums(&mut self, state: &State) {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(1);
        self.album_revision = NEXT.fetch_add(1, Ordering::Relaxed);
        let mode = state.fields.get("albumSort").and_then(Value::as_str);
        // Some album keys include a full folder. Hash each just once.
        let albums = &mut self.catalog.albums;
        let info = |g: &Group| &self.album_info[&g.key];
        match mode {
            Some("recent") => albums.sort_by_cached_key(|g| {
                let a = info(g);
                (Reverse(a.added), a.first)
            }),
            Some("year") => albums.sort_by_cached_key(|g| {
                let a = info(g);
                (Reverse(a.year), a.name_rank, a.first)
            }),
            Some("name") => albums.sort_by_cached_key(|g| {
                let a = info(g);
                (a.name_rank, a.first)
            }),
            _ => albums.sort_by_cached_key(|g| {
                let a = info(g);
                (a.artist_rank, a.year, a.name_rank, a.first)
            }),
        }
    }
    pub fn sort_songs(&mut self, state: &State) {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(1);
        self.song_order_revision = NEXT.fetch_add(1, Ordering::Relaxed);
        let sort = state.fields.get("sort").unwrap_or(&Value::Null);
        // Every stable page sort starts from library order (title, then artist).
        let key = sort["key"].as_str();
        let reverse = sort["dir"].as_f64().is_some_and(|d| d < 0.);
        if !reverse && !matches!(key, Some("artist" | "album" | "added" | "duration")) {
            self.songs = self.title_order.clone();
            self.catalog.songs = self.title_order.clone();
            self.display_rows = self.title_rows.clone();
            return;
        }
        let mut rows = self.title_rows.to_vec();
        let missing_last = |name: &str, rank| {
            if name.is_empty() {
                self.missing_rank
            } else {
                rank
            }
        };
        match key {
            Some("artist") => rows.sort_by_cached_key(|&row| {
                let s = self.by_id.at(row);
                (
                    missing_last(&s.artist, s.artist_rank),
                    s.album_rank,
                    s.track_order(),
                )
            }),
            Some("album") => rows.sort_by_cached_key(|&row| {
                let s = self.by_id.at(row);
                (
                    missing_last(&s.album, s.album_rank),
                    s.disc,
                    s.track_order(),
                )
            }),
            Some("added") => rows.sort_by_cached_key(|&row| Reverse(self.by_id.at(row).added)),
            Some("duration") => rows.sort_by(|&a, &b| {
                self.by_id
                    .at(a)
                    .duration
                    .total_cmp(&self.by_id.at(b).duration)
            }),
            _ => {}
        }
        if reverse {
            rows.reverse();
        }
        // The page and the queue read one list.
        self.songs = rows
            .iter()
            .map(|&row| self.by_id.at(row).id.clone())
            .collect();
        self.display_rows = rows.into();
        self.catalog.songs = self.songs.clone();
    }
    pub fn filtered(&self, ids: &Ids, terms: &[&str]) -> Ids {
        if Arc::ptr_eq(ids, &self.songs) {
            self.display_rows
                .iter()
                .map(|&row| self.by_id.at(row))
                .filter(|song| song.matches_terms(terms))
                .map(|song| song.id.clone())
                .collect()
        } else {
            ids.iter()
                .filter(|id| self.by_id[*id].matches_terms(terms))
                .cloned()
                .collect()
        }
    }
    pub fn refresh_lists(&mut self, state: &State) {
        self.refresh_likes(state);
        self.refresh_playlists(state);
    }
    pub fn refresh_likes(&mut self, state: &State) {
        let Some(liked) = state
            .fields
            .get("liked")
            .and_then(Value::as_object)
            .filter(|m| !m.is_empty())
        else {
            self.liked = Ids::default();
            return;
        };
        // Resolve the saved IDs once. The visible order still breaks ties,
        // including duplicate rows, followed by hidden songs in saved order.
        let mut marks = vec![None; self.by_id.len()];
        for (id, v) in liked {
            if !v.is_null()
                && v != false
                && v.as_i64() != Some(0)
                && let Some(i) = self.by_id.row(id)
            {
                marks[i] = Some(v);
            }
        }
        let hidden = state
            .fields
            .get("hidden")
            .and_then(Value::as_object)
            .into_iter()
            .flat_map(|entries| entries.keys())
            .filter(|id| state.hidden(id))
            .filter_map(|id| self.by_id.row(id).map(|row| row as u32));
        let mut ranked = Vec::with_capacity(liked.len().min(marks.len()));
        for row in self.display_rows.iter().copied().chain(hidden) {
            if let Some(v) = marks[row as usize] {
                ranked.push((Reverse(v.as_i64().unwrap_or(0)), row));
            }
        }
        ranked.sort_by_key(|&(when, _)| when);
        self.liked = ranked
            .into_iter()
            .map(|(_, row)| self.by_id.at(row).id.clone())
            .collect();
    }
    pub fn refresh_playlists(&mut self, state: &State) {
        let cats = crate::playlist_tree::cats(&state.fields);
        let mut lists: Vec<(usize, Playlist)> = state
            .fields
            .get("playlists")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|p| {
                let id: String = p["id"].as_str()?.into();
                let rank = crate::playlist_tree::rank(&cats, p);
                let pic = p["pic"]
                    .as_str()
                    .and_then(crate::playlist_art::path)
                    .map(|file| {
                        Arc::new(CoverSource {
                            details: CoverSource::details(&file.to_string_lossy(), None),
                            seed: format!("pl:{id}").into(),
                            ..Default::default()
                        })
                    });
                Some((
                    rank,
                    Playlist {
                        name: p["name"].as_str()?.into(),
                        entries: p["items"].as_array().map_or(0, Vec::len),
                        ids: p["items"]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .filter_map(|v| v.as_str().or(v["id"].as_str()))
                            .filter_map(|id| self.by_id.get(id).map(|s| s.id.clone()))
                            .collect(),
                        cat: rank.checked_sub(1),
                        pic,
                        id,
                    },
                ))
            })
            .collect();
        lists.sort_by_key(|(rank, _)| *rank);
        self.playlists = lists.into_iter().map(|(_, p)| p).collect();
        self.playlist_cats = cats;
        self.playlists_changed();
        self.playlist_content_revision = self.playlist_revision;
    }
    pub fn playlists_changed(&mut self) {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(1);
        self.playlist_revision = NEXT.fetch_add(1, Ordering::Relaxed);
    }
    pub fn search(&self, q: &str) -> Ids {
        let q = norm(q);
        self.search_terms(&q, &q.split_whitespace().collect::<Vec<_>>(), None)
    }

    /// Pass previous matches only when extending a normalized query on
    /// the same catalog. Ordering may change even on a one-letter edit.
    pub(super) fn search_terms<'s>(
        &'s self,
        q: &str,
        terms: &[&str],
        previous: Option<&Ids>,
    ) -> Ids {
        if q.is_empty() {
            return Ids::default();
        }
        // Rank in the same pass that finds matches. Keep only the song and its
        // two primary sort keys, consulting library order on title ties.
        let mut hits = Vec::new();
        let mut add = |song: &'s Song, copies: usize| {
            if let Some(rank) = song.match_rank(q, terms) {
                let key = (u64::from(rank) << 32) | u64::from(song.title_rank);
                hits.extend(std::iter::repeat_n((key, song), copies));
            }
        };
        // Following IDs in match order costs more per song than walking
        // contiguous rows. Only do it for a short list. It already includes
        // each visible copy of a repeated ID.
        if let Some(ids) = previous.filter(|ids| ids.len() <= self.by_id.values().len() / 8) {
            for id in ids.iter() {
                add(&self.by_id[id], 1);
            }
        } else {
            for song in self.by_id.values() {
                if song.visible_copies != 0 {
                    add(song, song.visible_copies as usize);
                }
            }
        }
        // The only equal full keys are repeated copies of the same song.
        hits.sort_unstable_by(|(a, lhs), (b, rhs)| {
            a.cmp(b)
                .then_with(|| lhs.library_index.cmp(&rhs.library_index))
        });
        hits.into_iter().map(|(_, song)| song.id.clone()).collect()
    }
    pub fn context_ids(&self, ctx: &Value) -> Ids {
        let k = ctx["key"].as_str().unwrap_or("");
        match ctx["kind"].as_str() {
            Some("liked") => self.liked.clone(),
            Some("pl") => self
                .playlists
                .iter()
                .find(|p| p.id == k)
                .map(|p| p.ids.clone())
                .unwrap_or_default(),
            Some("album" | "artist") => {
                let (groups, k) = if ctx["kind"] == "album" {
                    (&self.catalog.albums, self.catalog.resolve_album_key(k))
                } else {
                    (&self.catalog.artists, k)
                };
                groups
                    .iter()
                    .find(|g| g.key.as_ref() == k)
                    .map(|g| Arc::from(g.ids.as_slice()))
                    .unwrap_or_default()
            }
            Some("search") => self.search(k),
            _ => self.songs.clone(),
        }
    }
}
