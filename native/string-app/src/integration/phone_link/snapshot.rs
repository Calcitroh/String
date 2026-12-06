//! The snapshot: the library as String shows it, as one JSON document for the phone (wire format version 1).
use crate::playback::Session;
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    io::Write,
};

/// What the snapshot is made of, copied out of the session so the server never locks it.
pub struct Source {
    complete: bool,
    pub(super) pc_name: Option<String>,
    pub(super) profile: Option<String>,
    tint: &'static str,
    /// Settings → Themes: "string" or "forest".
    pub(super) theme: &'static str,
    art: &'static str,
    songs: Vec<SongOut>,
    albums: Vec<AlbumOut>,
    artists: Vec<ArtistOut>,
    liked: Vec<LikeOut>,
    playlists: Vec<PlaylistOut>,
    lyrics_shift: BTreeMap<String, f64>,
    loops: BTreeMap<String, LoopOut>,
    pub(super) lyrics_online: bool,
    /// With Translate on in String's Lyrics: the language and model (empty: the one String picks) of the
    /// translations it made, sent with the lyrics.
    pub(super) translation: Option<(String, String)>,
}

/// String's translation settings, when Translate is on in its Lyrics (`set.translate`, `trLang`, `trModel`).
pub(super) fn translation(s: &Session) -> Option<(String, String)> {
    (*s.setting("translate") == true).then(|| {
        let lang = s.setting("trLang").as_str().filter(|l| !l.is_empty()).unwrap_or("English");
        (lang.to_owned(), s.setting("trModel").as_str().unwrap_or("").to_owned())
    })
}

/// A song's loop, as String plays it (`Session::loop_for`): from `a` seconds to `b`, or to the song's end.
#[derive(Serialize, Debug, PartialEq)]
struct LoopOut {
    a: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    b: Option<f64>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SongOut {
    id: String,
    #[serde(skip)]
    path: String,
    title: String,
    artist: String,
    album: String,
    album_key: String,
    artist_key: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    revision: Option<String>,
    duration: f64,
    number: u32,
    disc: u32,
    year: u32,
}
#[derive(Serialize)]
struct AlbumOut {
    key: String,
    name: String,
    artist: String,
    year: u32,
    songs: Vec<String>,
}
#[derive(Serialize)]
struct ArtistOut {
    key: String,
    name: String,
    songs: Vec<String>,
}
#[derive(Serialize)]
struct LikeOut {
    song: String,
    at: i64,
}
#[derive(Serialize)]
struct PlaylistOut {
    id: String,
    name: String,
    songs: Vec<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Doc<'a> {
    api: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pc_name: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    profile: Option<&'a str>,
    complete: bool,
    tint: &'a str,
    theme: &'a str,
    art: &'a str,
    songs: Vec<SongDoc<'a>>,
    albums: &'a [AlbumOut],
    artists: &'a [ArtistOut],
    liked: &'a [LikeOut],
    playlists: &'a [PlaylistOut],
    lyrics_shift: &'a BTreeMap<String, f64>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    loops: &'a BTreeMap<String, LoopOut>,
}
#[derive(Serialize)]
struct SongDoc<'a> {
    #[serde(flatten)]
    song: &'a SongOut,
    navidrome: Option<&'a str>,
}

/// The document as sent: its version (the first 16 hex digits of the body's SHA-256), the body, and the body gzipped.
pub struct Built {
    pub version: String,
    pub body: Vec<u8>,
    pub gzip: Vec<u8>,
}

/// A snapshot is complete once a scan has finished in this run with no issues and none is running: only then may
/// the phone remove songs it no longer finds in it.
pub fn complete(scan_running: bool, last_clean: Option<bool>) -> bool {
    !scan_running && last_clean == Some(true)
}

impl Source {
    /// Resolve the phone's opaque ID only against visible library entries.
    pub(super) fn lyrics_song(&self, id: &str) -> Option<string_lyrics::Song<'_>> {
        let s = self.songs.iter().find(|s| s.id == id)?;
        Some(string_lyrics::Song {
            id: &s.id,
            path: s.path.as_ref(),
            title: &s.title,
            artist: &s.artist,
            album: &s.album,
            duration: s.duration,
        })
    }
    pub(super) fn shift(&self, id: &str) -> f64 {
        let shift = self.lyrics_shift.get(id).copied().unwrap_or_default();
        (shift.clamp(-30., 30.) * 10.).round() / 10.
    }
    pub fn complete(&self) -> bool {
        self.complete
    }
    pub fn from_session(s: &Session, complete: bool) -> Source {
        let m = &s.models;
        let visible: HashSet<&str> = m.songs.iter().map(String::as_str).collect();
        let keep = |ids: &[String]| -> Vec<String> {
            ids.iter()
                .filter(|id| visible.contains(id.as_str()))
                .cloned()
                .collect()
        };
        let songs = m
            .songs
            .iter()
            .filter_map(|id| m.by_id.get(id))
            .map(|x| SongOut {
                id: x.id.clone(),
                path: x.path.clone(),
                title: x.title.clone(),
                artist: x.artist.clone(),
                album: x.album.clone(),
                album_key: x.album_key.clone(),
                artist_key: x.artist_key.clone(),
                revision: s.library.tracks.get(x.library_index)
                    .filter(|t| t.size != 0 || t.mtime != 0)
                    .map(|t| format!("{}-{}", t.size, t.mtime)),
                duration: x.duration,
                number: x.number,
                disc: x.disc,
                year: x.year,
            })
            .collect();
        let albums = m
            .catalog
            .albums
            .iter()
            .filter_map(|g| {
                let songs = keep(&g.ids);
                let info = m.album_info.get(&g.key);
                (!songs.is_empty()).then(|| AlbumOut {
                    key: g.key.clone(),
                    name: g.name.clone(),
                    artist: info.map_or_else(String::new, |i| i.artist.clone()),
                    year: info.map_or(0, |i| i.year),
                    songs,
                })
            })
            .collect();
        let artists = m
            .catalog
            .artists
            .iter()
            .filter_map(|g| {
                let songs = keep(&g.ids);
                (!songs.is_empty()).then(|| ArtistOut {
                    key: g.key.clone(),
                    name: g.name.clone(),
                    songs,
                })
            })
            .collect();
        let times = s.state.fields.get("liked");
        let liked = m
            .liked
            .iter()
            .filter(|id| visible.contains(id.as_str()))
            .map(|id| LikeOut {
                song: id.clone(),
                at: times.and_then(|t| t[id.as_str()].as_f64()).unwrap_or(0.) as i64,
            })
            .collect();
        let playlists = m
            .playlists
            .iter()
            .map(|p| PlaylistOut {
                id: p.id.clone(),
                name: p.name.clone(),
                songs: keep(&p.ids),
            })
            .collect();
        let lyrics_shift = s
            .field("lyricsShift")
            .as_object()
            .into_iter()
            .flatten()
            .filter(|(id, _)| visible.contains(id.as_str()))
            .filter_map(|(id, v)| {
                v.as_f64()
                    .filter(|v| v.is_finite() && *v != 0.)
                    .map(|v| (id.clone(), v))
            })
            .collect();
        let loops = s
            .field("loops")
            .as_object()
            .into_iter()
            .flatten()
            .filter(|(id, _)| visible.contains(id.as_str()))
            .filter_map(|(id, _)| {
                s.loop_for(id)
                    .map(|range| (id.clone(), LoopOut { a: range.start, b: range.end }))
            })
            .collect();
        Source {
            complete,
            profile: None,
            pc_name: None,
            tint: match s.setting("tint").as_str() {
                Some("arc") => "arc",
                Some("ember") => "ember",
                _ => "mono",
            },
            theme: match s.setting("theme").as_str() {
                Some("forest") => "forest",
                _ => "string",
            },
            art: if *s.setting("artMono") == false {
                "colour"
            } else {
                "tinted"
            },
            songs,
            albums,
            artists,
            liked,
            playlists,
            lyrics_shift,
            loops,
            lyrics_online: *s.setting("lyricsOnline") == true,
            translation: translation(s),
        }
    }
}

/// The document for `source`, with each song's Navidrome id from `navidrome` (keyed by String's song id).
pub fn build(source: &Source, navidrome: &HashMap<String, String>) -> Built {
    // Navidrome can store a Windows library root with forward slashes even when relative paths use backslashes.
    let media: HashMap<_, _> = navidrome.iter().map(|(k, v)| (k.replace('/', r"\"), v.as_str())).collect();
    let doc = Doc {
        api: 1,
        pc_name: source.pc_name.as_deref(),
        profile: source.profile.as_deref(),
        complete: source.complete,
        tint: source.tint,
        theme: source.theme,
        art: source.art,
        songs: source
            .songs
            .iter()
            .map(|song| SongDoc {
                song,
                navidrome: media.get(&song.id.replace('/', r"\")).copied(),
            })
            .collect(),
        albums: &source.albums,
        artists: &source.artists,
        liked: &source.liked,
        playlists: &source.playlists,
        lyrics_shift: &source.lyrics_shift,
        loops: &source.loops,
    };
    let body = serde_json::to_vec(&doc).expect("plain JSON values");
    let version = Sha256::digest(&body)
        .iter()
        .take(8)
        .map(|b| format!("{b:02x}"))
        .collect();
    let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    gz.write_all(&body).expect("writing to memory");
    let gzip = gz.finish().expect("writing to memory");
    Built {
        version,
        body,
        gzip,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::playback::Session;
    use serde_json::{Value, json};
    use std::{collections::HashMap, io::Read};
    use string_core::{library::Library, state::State};

    const ONE: &str = r"d:\music\a\b\01 one.flac";
    const TWO: &str = r"d:\music\a\b\02 two.flac";
    const THREE: &str = r"d:\music\a\b\03 three.flac";

    fn session(fields: Value) -> Session {
        let tracks = json!([
            {"path": ONE, "title": "One", "artist": "Artist", "album": "Bay", "albumArtist": "Artist", "track": 1, "duration": 200},
            {"path": TWO, "title": "Two", "artist": "Artist", "album": "Bay", "albumArtist": "Artist", "track": 2, "duration": 210},
            {"path": THREE, "title": "Three", "artist": "Artist", "album": "Bay", "albumArtist": "Artist", "track": 3, "duration": 220},
        ]);
        let library: Library = serde_json::from_value(json!({"v": 1, "tracks": tracks})).unwrap();
        let mut state = State::default();
        for (k, v) in fields.as_object().unwrap() {
            state.fields.insert(k.clone(), v.clone());
        }
        let mut s = Session::new(state, Default::default(), library);
        s.rebuild();
        s
    }
    fn doc(s: &Session, navidrome: &HashMap<String, String>) -> Value {
        serde_json::from_slice(&build(&Source::from_session(s, true), navidrome).body).unwrap()
    }
    fn none() -> HashMap<String, String> {
        HashMap::new()
    }
    fn ids(v: &Value) -> Vec<&str> {
        v.as_array()
            .unwrap()
            .iter()
            .map(|x| x.as_str().unwrap())
            .collect()
    }

    #[test]
    fn hidden_songs_never_leave() {
        let s = session(json!({
            "hidden": {TWO: true},
            "liked": {TWO: 5, ONE: 4},
            "playlists": [{"id": "p", "name": "Road", "items": [TWO, ONE]}],
            "lyricsShift": {TWO: 0.5, ONE: -0.3},
        }));
        let built = build(&Source::from_session(&s, true), &none());
        let text = String::from_utf8(built.body.clone()).unwrap();
        assert!(!text.contains("02 two"), "{text}");
        let d: Value = serde_json::from_slice(&built.body).unwrap();
        assert_eq!(ids(&d["albums"][0]["songs"]), [ONE, THREE]);
        assert_eq!(d["lyricsShift"], json!({ONE: -0.3}));
        assert_eq!(d["songs"].as_array().unwrap().len(), 2);
    }

    #[test]
    fn loops_go_to_the_phone_as_string_plays_them() {
        let s = session(json!({
            "hidden": {TWO: true},
            "loops": {
                ONE: {"a": 2, "b": 4.5},
                TWO: {"a": 3, "b": 9},
                THREE: {"a": 1, "b": 1.5},
                r"d:\music\gone.flac": {"a": 1, "b": 9},
            },
        }));
        let d = doc(&s, &none());
        assert_eq!(d["loops"], json!({ONE: {"a": 2.0, "b": 4.5}}), "hidden, too short and gone songs stay out");
        let open = session(json!({"loops": {THREE: {"a": 30}}}));
        assert_eq!(doc(&open, &none())["loops"], json!({THREE: {"a": 30.0}}), "no end: to the song's end");
        assert!(doc(&session(json!({})), &none()).get("loops").is_none());
    }

    #[test]
    fn names_are_strings_after_edit_info() {
        let s = session(json!({"edits": {ONE: {"title": "Edited", "artist": "New Name"}}}));
        let d = doc(&s, &none());
        let one = d["songs"]
            .as_array()
            .unwrap()
            .iter()
            .find(|x| x["id"] == ONE)
            .unwrap();
        assert_eq!(
            (one["title"].as_str(), one["artist"].as_str()),
            (Some("Edited"), Some("New Name"))
        );
        assert_eq!(one["number"], 1);
        assert_eq!(one["duration"], 200.0);
    }

    #[test]
    fn albums_join_as_string_shows_them() {
        let x = r"d:\music\x\shared\01 a.flac";
        let y = r"d:\music\y\shared\02 b.flac";
        let library: Library = serde_json::from_value(json!({"v": 1, "tracks": [
            {"path": x, "title": "A", "artist": "Duo", "album": "Shared", "albumArtist": "Duo", "track": 1},
            {"path": y, "title": "B", "artist": "Duo", "album": "Shared", "albumArtist": "Duo", "track": 2},
        ]}))
        .unwrap();
        let mut s = Session::new(State::default(), Default::default(), library);
        s.rebuild();
        let d = doc(&s, &none());
        assert_eq!(d["albums"].as_array().unwrap().len(), 1);
        assert_eq!(ids(&d["albums"][0]["songs"]), [x, y]);
        assert_eq!(d["albums"][0]["name"], "Shared");
        assert_eq!(d["albums"][0]["artist"], "Duo");
        let key = d["albums"][0]["key"].clone();
        assert!(
            d["songs"]
                .as_array()
                .unwrap()
                .iter()
                .all(|x| x["albumKey"] == key)
        );
        assert_eq!(d["artists"][0]["name"], "Duo");
    }

    #[test]
    fn liked_newest_first_with_time() {
        let d = doc(&session(json!({"liked": {ONE: 100, TWO: 200}})), &none());
        assert_eq!(
            d["liked"],
            json!([{"song": TWO, "at": 200}, {"song": ONE, "at": 100}])
        );
    }

    #[test]
    fn playlists_drop_unknown_songs() {
        let s = session(json!({"playlists": [
            {"id": "p", "name": "Road", "items": [THREE, r"d:\gone.flac", ONE]},
            {"id": "q", "name": "Empty", "items": []},
        ]}));
        let d = doc(&s, &none());
        assert_eq!(d["playlists"][0]["name"], "Road");
        assert_eq!(ids(&d["playlists"][0]["songs"]), [THREE, ONE]);
        assert_eq!(d["playlists"][1]["songs"], json!([]));
    }

    #[test]
    fn navidrome_ids_by_path() {
        let d = doc(
            &session(json!({})),
            &HashMap::from([(ONE.to_string(), "m1".to_string())]),
        );
        let songs = d["songs"].as_array().unwrap();
        let by = |id: &str| songs.iter().find(|x| x["id"] == id).unwrap()["navidrome"].clone();
        assert_eq!(by(ONE), json!("m1"));
        assert_eq!(by(TWO), Value::Null);
    }

    #[test]
    fn forward_slash_library_root_matches_the_scanned_windows_song() {
        let ids = HashMap::from([(r"d:/music/a\b\01 one.flac".into(), "m1".into())]);
        let snapshot = doc(&session(json!({})), &ids);
        let one = snapshot["songs"].as_array().unwrap().iter().find(|song| song["id"] == ONE).unwrap();
        assert_eq!(one["navidrome"], "m1");
    }

    #[test]
    fn the_theme_goes_to_the_phone() {
        assert_eq!(doc(&session(json!({})), &none())["theme"], "string");
        assert_eq!(doc(&session(json!({"set": {"theme": "forest"}})), &none())["theme"], "forest");
        assert_eq!(doc(&session(json!({"set": {"theme": "lagoon"}})), &none())["theme"], "string");
    }

    #[test]
    fn tint_and_art_settings() {
        let d = doc(&session(json!({})), &none());
        assert_eq!(
            (d["tint"].as_str(), d["art"].as_str()),
            (Some("mono"), Some("tinted"))
        );
        let d = doc(
            &session(json!({"set": {"tint": "arc", "artMono": false}})),
            &none(),
        );
        assert_eq!(
            (d["tint"].as_str(), d["art"].as_str()),
            (Some("arc"), Some("colour"))
        );
        let d = doc(&session(json!({"set": {"tint": "pink"}})), &none());
        assert_eq!(d["tint"], "mono");
        assert_eq!(
            (d["api"].as_u64(), d["complete"].as_bool()),
            (Some(1), Some(true))
        );
    }

    #[test]
    fn same_id_replacement_changes_the_revision_and_version() {
        let mut s = session(json!({}));
        let ids = HashMap::from([(ONE.to_string(), "media".to_string())]);
        s.library.tracks[0].size = 100;
        s.library.tracks[0].mtime = 20;
        let before = build(&Source::from_session(&s, true), &ids);
        s.library.tracks[0].mtime = 21;
        let after = build(&Source::from_session(&s, true), &ids);
        assert_ne!(before.version, after.version);
        let doc: Value = serde_json::from_slice(&after.body).unwrap();
        let song = doc["songs"].as_array().unwrap().iter().find(|s| s["id"] == ONE).unwrap();
        assert_eq!(song["navidrome"], "media");
        assert_eq!(song["revision"], "100-21");
    }

    #[test]
    fn version_follows_content() {
        let mut s = session(json!({"liked": {ONE: 1}}));
        let a = build(&Source::from_session(&s, true), &none());
        let b = build(&Source::from_session(&s, true), &none());
        assert_eq!(a.version, b.version);
        assert_eq!(a.version.len(), 16);
        s.state
            .fields
            .insert("liked".into(), json!({ONE: 1, TWO: 2}));
        s.rebuild();
        let c = build(&Source::from_session(&s, true), &none());
        assert_ne!(a.version, c.version);
        let d = build(&Source::from_session(&s, false), &none());
        assert_ne!(c.version, d.version);
    }

    #[test]
    fn gzip_is_the_same_body() {
        let built = build(&Source::from_session(&session(json!({})), true), &none());
        let mut plain = vec![];
        flate2::read::GzDecoder::new(&built.gzip[..])
            .read_to_end(&mut plain)
            .unwrap();
        assert_eq!(plain, built.body);
    }

    /// The made-up library the phone's tests read (`ios/StringTests/Fixtures/snapshot-v1.json`), so String and the
    /// phone agree on the wire format. After a deliberate change, `STRING_WRITE_PHONE_FIXTURE=1` writes it again.
    #[test]
    fn phone_fixture_is_current() {
        let harbour = r"d:\music\morrow lane\glass harbour\";
        let dawn = r"d:\music\shiokaze ensemble\夜明けの手紙\";
        let drive = r"d:\music\atlas kite\songs for the long drive home\";
        let p = |folder: &str, file: &str| format!("{folder}{file}");
        let tide = p(harbour, "01 tidewater.flac");
        let lamps = p(harbour, "02 lamps along the quay.flac");
        let glass = p(harbour, "03 glass harbour.flac");
        let master = p(harbour, "04 harbourmaster.flac");
        let long_way = p(dawn, "01 遠回り.opus");
        let lantern = p(dawn, "02 paper lantern.opus");
        let ferry = r"d:\music\cinder bloom\lowlight ferry.mp3".to_string();
        let slow = p(drive, "01 slow tide (full night).flac");
        let marker = p(drive, "02 mile marker.flac");
        let long_album = "Songs for the Long Drive Home, After the Last Ferry Has Left the Docks";
        let t = |path: &str, title: &str, artist: &str, album: &str, n: u32, secs: f64, year: u32| {
            json!({"path": path, "title": title, "artist": artist, "album": album, "albumArtist": artist,
                   "track": n, "duration": secs, "year": year})
        };
        let library: Library = serde_json::from_value(json!({"v": 1, "tracks": [
            t(&tide, "Tidewater", "Morrow Lane", "Glass Harbour", 1, 214., 2019),
            t(&lamps, "Lamps Along the Quay", "Morrow Lane", "Glass Harbour", 2, 251., 2019),
            t(&glass, "Glass Harbour", "Morrow Lane", "Glass Harbour", 3, 287., 2019),
            t(&master, "Harbourmaster", "Morrow Lane", "Glass Harbour", 4, 247., 2019),
            t(&long_way, "遠回り", "Shiokaze Ensemble", "夜明けの手紙", 1, 281., 2021),
            t(&lantern, "Paper Lantern", "Shiokaze Ensemble", "夜明けの手紙", 2, 198., 2021),
            t(&ferry, "Lowlight Ferry", "Cinder Bloom", "Lowlight Ferry", 1, 203., 2023),
            t(&slow, "Slow Tide (Full Night)", "Atlas Kite", long_album, 1, 3723., 2020),
            t(&marker, "Mile Marker", "Atlas Kite", long_album, 2, 238., 2020),
        ]}))
        .unwrap();
        let mut state = State::default();
        let fields = json!({
            "set": {"tint": "arc"},
            "hidden": {&master: true},
            "liked": {&tide: 1_764_806_400_000_i64, &long_way: 1_764_892_800_000_i64, &slow: 1_764_720_000_000_i64},
            "playlists": [
                {"id": "night-drive", "name": "Night drive", "items": [&slow, &glass, &master, &lantern]},
                {"id": "new-playlist", "name": "New playlist", "items": []},
            ],
            "lyricsShift": {&glass: 0.4, &master: 1.0},
        });
        for (k, v) in fields.as_object().unwrap() {
            state.fields.insert(k.clone(), v.clone());
        }
        let mut s = Session::new(state, Default::default(), library);
        s.rebuild();
        let navidrome = HashMap::from([(tide.clone(), "nd0001".to_string()), (ferry.clone(), "nd0007".to_string())]);
        let made = doc(&s, &navidrome);

        let file = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../ios/StringTests/Fixtures/snapshot-v1.json");
        if std::env::var_os("STRING_WRITE_PHONE_FIXTURE").is_some() {
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            let text = serde_json::to_string_pretty(&made).unwrap() + "\n";
            std::fs::write(&file, text).unwrap();
        }
        let kept: Value = std::fs::read(&file)
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or(Value::Null);
        assert!(
            kept == made,
            "{} is out of date: run this test with STRING_WRITE_PHONE_FIXTURE=1 after a deliberate change",
            file.display()
        );
        assert_eq!(made["songs"].as_array().unwrap().len(), 8, "the hidden song stays out");
    }

    #[test]
    fn snapshot_incomplete_until_clean_scan() {
        assert!(!complete(true, Some(true)));
        assert!(!complete(false, None));
        assert!(!complete(false, Some(false)));
        assert!(complete(false, Some(true)));
    }
}
