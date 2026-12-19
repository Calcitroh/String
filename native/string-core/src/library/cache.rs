//! Stream ordinary cache rows. Anything needing compatibility or repair still
//! goes through the original whole-document reader, including version checks.
use super::labels::Labels;
use super::*;
use serde::de::{Error, MapAccess, SeqAccess, Visitor};

#[derive(Deserialize)]
#[serde(field_identifier, rename_all = "camelCase")]
enum Field {
    V,
    Saved,
    Tracks,
}
// Read known fields directly into their final slots. The usual cache
// contains tens of thousands of these objects. Building a JSON map for
// each one and cloning its strings into Track doubles the string traffic.
// Assignments preserve the general reader's last-key-wins rule. Any
// type error still sends the whole document through the repair path.
#[derive(Deserialize)]
#[serde(field_identifier, rename_all = "camelCase")]
enum Key {
    Path,
    FileKey,
    Size,
    Mtime,
    Added,
    Cover,
    Art,
    ReadError,
    Format,
    Title,
    Artist,
    Album,
    AlbumArtist,
    Track,
    Disc,
    Year,
    Genre,
    Duration,
    Other(String),
}

// The ordinary case is a JSON number. Match the legacy reader's
// conversion for text and sparse or malformed tags without first
// materializing a serde_json::Value for every number in every track.
enum Number {
    Whole,
    Seconds,
}
impl<'de> serde::de::DeserializeSeed<'de> for Number {
    type Value = f64;
    fn deserialize<D: serde::Deserializer<'de>>(self, d: D) -> Result<Self::Value, D::Error> {
        d.deserialize_any(self)
    }
}
impl<'de> Visitor<'de> for Number {
    type Value = f64;
    fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("a numeric tag")
    }
    fn visit_u64<E: Error>(self, n: u64) -> Result<f64, E> {
        Ok(n as f64)
    }
    fn visit_i64<E: Error>(self, n: i64) -> Result<f64, E> {
        Ok(n.max(0) as f64)
    }
    fn visit_f64<E: Error>(self, n: f64) -> Result<f64, E> {
        Ok(if n.is_finite() && n >= 0. { n } else { 0. })
    }
    fn visit_str<E: Error>(self, s: &str) -> Result<f64, E> {
        if matches!(self, Self::Seconds) {
            self.visit_f64(s.trim().parse().unwrap_or(0.))
        } else {
            Ok(f64::from(s.trim().parse::<u32>().unwrap_or(0)))
        }
    }
    fn visit_unit<E: Error>(self) -> Result<f64, E> {
        Ok(0.)
    }
    fn visit_bool<E: Error>(self, _v: bool) -> Result<f64, E> {
        Ok(0.)
    }
    fn visit_seq<A: SeqAccess<'de>>(self, seq: A) -> Result<f64, A::Error> {
        let _: serde_json::Value =
            Deserialize::deserialize(serde::de::value::SeqAccessDeserializer::new(seq))?;
        Ok(0.)
    }
    fn visit_map<M: MapAccess<'de>>(self, map: M) -> Result<f64, M::Error> {
        let d = serde::de::value::MapAccessDeserializer::new(map);
        if matches!(self, Self::Seconds) {
            crate::tags::lenient_f64(d)
        } else {
            crate::tags::lenient_u32(d).map(f64::from)
        }
    }
}

// Build paths and tag text directly from the reader's temporary buffer.
// Keep pictures separate from the small, frequently repeated labels.
#[derive(Default)]
struct TextIndex {
    labels: Labels,
    pictures: Labels,
}

enum Text<'a> {
    Unique,
    Shared(&'a mut Labels),
}
impl<'de> serde::de::DeserializeSeed<'de> for Text<'_> {
    type Value = std::sync::Arc<str>;
    fn deserialize<D: serde::Deserializer<'de>>(self, d: D) -> Result<Self::Value, D::Error> {
        d.deserialize_str(self)
    }
}
impl Visitor<'_> for Text<'_> {
    type Value = std::sync::Arc<str>;
    fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("a song or picture path or a text tag")
    }
    fn visit_str<E: Error>(self, s: &str) -> Result<Self::Value, E> {
        if s.is_empty() {
            return Ok(Default::default());
        }
        match self {
            Self::Unique => Ok(s.into()),
            Self::Shared(names) => Ok(names.read(s)),
        }
    }
}

struct Row<'a>(&'a mut TextIndex);
impl<'de> serde::de::DeserializeSeed<'de> for Row<'_> {
    type Value = Track;
    fn deserialize<D: serde::Deserializer<'de>>(self, d: D) -> Result<Self::Value, D::Error> {
        struct Reader<'a>(&'a mut TextIndex);
        impl<'de> Visitor<'de> for Reader<'_> {
            type Value = Track;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("a cached track object")
            }
            fn visit_map<M: MapAccess<'de>>(self, mut map: M) -> Result<Track, M::Error> {
                // Default only the missing text. Creating a Track first would
                // retain and release eight empty Arcs even for fully tagged songs.
                let mut path = None;
                let mut file_key = String::new();
                let mut cover = None;
                let mut size = 0;
                let mut mtime = 0;
                let mut added = None;
                let mut art = Art::None;
                let mut read_error = 0;
                let mut extra = Fields::new();
                let mut format = None;
                let mut title = None;
                let mut artist = None;
                let mut album = None;
                let mut album_artist = None;
                let mut genre = None;
                let mut track = 0;
                let mut disc = 0;
                let mut year = 0;
                let mut duration = 0.;
                while let Some(key) = map.next_key()? {
                    match key {
                        Key::Path => path = Some(map.next_value_seed(Text::Unique)?),
                        Key::FileKey => file_key = map.next_value()?,
                        Key::Size => size = map.next_value()?,
                        Key::Mtime => mtime = map.next_value()?,
                        Key::Added => added = map.next_value()?,
                        Key::Cover => {
                            cover = Some(map.next_value_seed(Text::Shared(&mut self.0.pictures))?)
                        }
                        Key::Art => {
                            // A normal scan writes just this flag. Avoid building
                            // an owned map and key for each embedded picture.
                            let raw = map.next_value::<&serde_json::value::RawValue>()?;
                            art = match raw.get() {
                                r#"{"p":1}"# => Art::Present,
                                "null" => Art::None,
                                text => serde_json::from_str(text).map_err(M::Error::custom)?,
                            };
                        }
                        Key::ReadError => read_error = map.next_value()?,
                        Key::Format => {
                            format = Some(map.next_value_seed(Text::Shared(&mut self.0.labels))?)
                        }
                        Key::Title => title = Some(map.next_value_seed(Text::Unique)?),
                        Key::Artist => {
                            artist = Some(map.next_value_seed(Text::Shared(&mut self.0.labels))?)
                        }
                        Key::Album => {
                            album = Some(map.next_value_seed(Text::Shared(&mut self.0.labels))?)
                        }
                        Key::AlbumArtist => {
                            album_artist =
                                Some(map.next_value_seed(Text::Shared(&mut self.0.labels))?)
                        }
                        Key::Genre => {
                            genre = Some(map.next_value_seed(Text::Shared(&mut self.0.labels))?)
                        }
                        // The saturating cast also caps overlarge integers at u32::MAX.
                        Key::Track => track = map.next_value_seed(Number::Whole)? as u32,
                        Key::Disc => disc = map.next_value_seed(Number::Whole)? as u32,
                        Key::Year => year = map.next_value_seed(Number::Whole)? as u32,
                        Key::Duration => duration = map.next_value_seed(Number::Seconds)?,
                        Key::Other(name) => {
                            if name.starts_with("$serde_json::") {
                                return Err(M::Error::custom("special JSON field"));
                            }
                            extra.insert(name, map.next_value()?);
                        }
                    }
                }
                let path = path
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| M::Error::custom("cache needs repair"))?;
                Ok(Track {
                    path,
                    file_key,
                    cover: cover.unwrap_or_default(),
                    size,
                    mtime,
                    added,
                    art,
                    read_error,
                    extra,
                    tags: Tags {
                        format: format.unwrap_or_default(),
                        title: title.unwrap_or_default(),
                        artist: artist.unwrap_or_default(),
                        album: album.unwrap_or_default(),
                        album_artist: album_artist.unwrap_or_default(),
                        genre: genre.unwrap_or_default(),
                        track,
                        disc,
                        year,
                        duration,
                    },
                })
            }
        }
        d.deserialize_map(Reader(self.0))
    }
}
// JSON arrays don't report their length. Count the usual first field of
// each track as a capacity hint. Whitespace, escaped keys and extensions
// may affect the estimate but never determine which rows actually load.
struct Rows<'a>(&'a [u8]);

impl<'de> serde::de::DeserializeSeed<'de> for Rows<'_> {
    type Value = Vec<Track>;
    fn deserialize<D: serde::Deserializer<'de>>(self, d: D) -> Result<Self::Value, D::Error> {
        d.deserialize_seq(self)
    }
}

impl<'de> Visitor<'de> for Rows<'_> {
    type Value = Vec<Track>;
    fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("a library track list")
    }
    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
        // Keep the reservation proportional to the input and bounded even
        // if a malformed document repeats this prefix in unrelated objects.
        let limit = (self.0.len() / 128).min(250_000);
        let count = memchr::memmem::find_iter(self.0, br#"{"path":""#)
            .take(limit)
            .count();
        let mut tracks = Vec::with_capacity(count);
        // Exact spelling only. Release the lookup table when this load ends.
        let mut text = TextIndex::default();
        while let Some(track) = seq.next_element_seed(Row(&mut text))? {
            tracks.push(track);
        }
        tracks.shrink_to_fit();
        Ok(tracks)
    }
}

struct Cache<'a>(&'a [u8]);
impl<'de> Visitor<'de> for Cache<'_> {
    type Value = Library;
    fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("a cached library object")
    }
    fn visit_map<M: MapAccess<'de>>(self, mut map: M) -> Result<Library, M::Error> {
        let mut v = None;
        let mut saved = None;
        let mut tracks = None;
        while let Some(key) = map.next_key()? {
            match key {
                Field::V if v.is_none() => v = Some(map.next_value::<u32>()?),
                Field::Saved if saved.is_none() => saved = Some(map.next_value()?),
                Field::Tracks if tracks.is_none() => {
                    tracks = Some(map.next_value_seed(Rows(self.0))?)
                }
                _ => return Err(M::Error::custom("duplicate library field")),
            }
        }
        if v != Some(1) {
            return Err(M::Error::custom("unsupported library version"));
        }
        Ok(Library {
            saved: saved.flatten(),
            tracks: tracks.ok_or_else(|| M::Error::missing_field("tracks"))?,
            ..Library::default()
        })
    }
}

impl Library {
    pub(crate) fn read_cache(bytes: &[u8]) -> Option<Self> {
        let mut reader = serde_json::Deserializer::from_slice(bytes);
        let lib = serde::Deserializer::deserialize_map(&mut reader, Cache(bytes)).ok()?;
        reader.end().ok()?;
        Some(lib)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn same_as_full(source: &str) {
        let value: Value = serde_json::from_str(source).unwrap();
        let old = serde_json::from_value::<Library>(value).unwrap();
        let new = Library::read_cache(source.as_bytes()).unwrap();
        assert_eq!(
            serde_json::to_vec(&new).unwrap(),
            serde_json::to_vec(&old).unwrap(),
            "{source}"
        );
    }

    #[test]
    fn direct_rows_keep_tags_extra_fields_escapes_and_duplicate_keys() {
        same_as_full(
            r#"{"v":1,"tracks":[
           {"path":"D:\\music\\old.mp3","fileKey":"abc","size":18446744073709551615,"mtime":-5,"added":-4,"art":{"p":1},
           "format":"MP3","title":"new","artist":"A","album":"the album","albumArtist":"B","disc":2,"track":12,"year":2018,
           "genre":"R&B","duration":0.10000000000000001,"readError":1,"cover":"test.jpg","other":{"items":[true,null,""]}},
           {"path":"b","path":"C","album\u0041rtist":"A","artist":"a","artist":"b","old":1,"old":2,"art":{"p":0,"o":92,"n":123}},
           {"\u0070ath":"x\u0000\ud834\udd1e","album":"\u00e5","e\u0078t":true,"added":null,"art":null}
        ],"saved":-11}"#,
        );
        for x in [
            "null",
            "false",
            "0",
            "-0",
            "-42.9",
            "1e3",
            "4294967297",
            "18446744073709551615",
            "18446744073709551616",
            "1.7976931348623157e308",
            "1e-307",
            "4.9",
            r#""   42 ""#,
            r#""-5""#,
            r#""4294967296""#,
            r#""-0.0""#,
            r#""3e2""#,
            r#""Infinity""#,
            r#""NaN""#,
            r#""invalid""#,
            "[]",
            "{}",
            "[1,true,[2,3],null]",
            r#"{"nested":[null,1,"str"]}"#,
        ] {
            let source =
                r#"{"v":1,"tracks":[{"path":"a","track":@,"year":@,"disc":@,"duration":@}]}"#
                    .replace('@', x);
            same_as_full(&source);
        }
    }
    #[test]
    fn ordinary_cache_equals_the_general_reader() {
        let bytes =
            br#" {"tracks":[{"path":"a","title":"old","title":"new","art":{"p":1},"extra":[1,2]},
            {"path":"b","track":4294967296,"art":{"o":5,"n":9},"genre":"jazz"}],"saved":77,"v":1}"#;
        let value: Value = serde_json::from_slice(bytes).unwrap();
        let old = serde_json::from_value::<Library>(value).unwrap();
        let new = Library::read_cache(bytes).unwrap();
        assert_eq!(
            serde_json::to_vec(&new).unwrap(),
            serde_json::to_vec(&old).unwrap()
        );
    }

    #[test]
    fn track_estimate_is_only_a_hint_and_old_pictures_round_trip() {
        // The first row has extra matches. The others skip the fast prefix
        // through whitespace, a different key order or an escaped key.
        same_as_full(
            r#"{"tracks":[
            {"path":"x","art":{"p":1},"extra":[{"path":"a"},{"path":"b"},{"path":"c"}]},
            { "path":"y","art":{ "p" : 1}},
            {"title":"edition","path":"z","art":{"o":12,"n":33}},
            {"\u0070ath":"w","art":{"p":1,"p":0,"note":[1,2]}},
            {"path":"old","art":"old format"},
            {"path":"empty","art":null}
        ],"v":1,"saved":null}"#,
        );
        let source = format!(
            r#"{{"v":1,"tracks":[{}]}}"#,
            (0..3000)
                .map(|n| format!(r#"{{ "path" : "{n}"}}"#))
                .collect::<Vec<_>>()
                .join(",")
        );
        same_as_full(&source);
    }

    #[test]
    fn cache_shares_exact_labels_without_changing_spelling_or_later_edits() {
        use std::sync::Arc;
        let source = r#"{"tracks":[
            {"path":"a","artist":"Été","album":"雨","albumArtist":"Été","format":"flac","genre":"Rock"},
            {"path":"b","artist":"ÉTÉ","album":"雨","format":"flac","genre":"Rock "},
            {"path":"c","artist":"Old","artist":"\u00c9t\u00e9","genre":"Rock","format":"FLAC"},
            {"path":"d","artist":"Old","genre":"Rock","albumArtist":"雨"}
        ],"v":1}"#;
        same_as_full(source);
        let mut cache = Library::read_cache(source.as_bytes()).unwrap();
        let [a, b, c, d] = cache.tracks.as_mut_slice() else {
            panic!("four tracks")
        };
        assert!(Arc::ptr_eq(&a.tags.artist, &a.tags.album_artist));
        assert!(Arc::ptr_eq(&a.tags.artist, &c.tags.artist));
        assert!(Arc::ptr_eq(&a.tags.format, &b.tags.format));
        assert!(Arc::ptr_eq(&a.tags.album, &b.tags.album));
        assert!(Arc::ptr_eq(&a.tags.album, &d.tags.album_artist));
        assert!(Arc::ptr_eq(&a.tags.genre, &d.tags.genre));
        assert_eq!(&*b.tags.genre, "Rock ");
        assert_eq!(&*b.tags.artist, "ÉTÉ");
        assert_eq!(&*c.tags.format, "FLAC");
        assert_eq!(&*d.tags.artist, "Old");
        a.tags.artist = "Edited".into();
        assert_eq!(&*c.tags.artist, "Été");
    }

    #[test]
    fn repeated_cover_keys_keep_only_the_final_path_in_the_index() {
        let raw = br#"{"v":1,"tracks":[
            {"path":"a","cover":"one"},
            {"path":"b","cover":"two","cover":"one","cover":"three"},
            {"path":"c","cover":"two","cover":""},
            {"path":"d","cover":"one","cover":"two"},
            {"path":"e","cover":"three"},
            {"path":"f","cover":"one"},
            {"path":"g","cover":"two"}
        ]}"#;
        let lib = Library::read_cache(raw).unwrap();
        let paths: Vec<_> = lib.tracks.iter().map(|t| &t.cover).collect();
        for (i, s) in ["one", "three", "", "two", "three", "one", "two"]
            .into_iter()
            .enumerate()
        {
            assert_eq!(&**paths[i], s);
        }
        for (i, j) in [(0, 5), (1, 4), (3, 6)] {
            assert!(std::sync::Arc::ptr_eq(paths[i], paths[j]));
        }
    }

    #[test]
    fn shared_picture_paths_preserve_spelling_and_outlive_the_reader() {
        let input = r#"{"v":1,"tracks":[
            {"path":"a","cover":"One\\cover.jpg"},
            {"path":"b","cover":"one\\cover.jpg"},
            {"path":"c","cover":"One\\cover.jpg"},
            {"path":"d","cover":""},
            {"path":"e","cover":"obsolete","cover":"One\\cover.jpg"},
            {"path":"f","cover":"One\u005ccover.jpg"}
        ]}"#;
        same_as_full(input);
        let mut lib = Library::read_cache(input.as_bytes()).unwrap();
        let first = lib.tracks[0].cover.clone();
        assert_eq!(&*lib.tracks[1].cover, "one\\cover.jpg");
        assert!(lib.tracks[3].cover.is_empty());
        for i in [2, 4, 5] {
            assert!(std::sync::Arc::ptr_eq(&first, &lib.tracks[i].cover));
        }
        lib.tracks[0].cover = "new.png".into();
        drop(lib);
        assert_eq!(&*first, "One\\cover.jpg");
    }

    #[test]
    fn nonstandard_caches_return_to_the_compatibility_reader() {
        for text in [
            r#"[1,null,[]]"#,
            r#"{"v":2,"tracks":[]}"#,
            r#"{"v":"1","tracks":[]}"#,
            r#"{"v":1,"tracks":[{"path":""}]}"#,
            r#"{"v":1,"tracks":[{"path":"a","size":false}]}"#,
            r#"{"v":1,"tracks":[["path","test"]]}"#,
            r#"{"v":1,"tracks":[{"path":"ok"},{"path":12}]}"#,
            r#"{"v":1,"tracks":[{"path":"ok","readError":300}]}"#,
            r#"{"v":1,"tracks":[{"path":"a"}],"extension":true}"#,
            r#"{"v":1,"tracks":[],"tracks":[]}"#,
            r#"{"v":1,"tracks":[],"v":1}"#,
            r#"{"tracks":[],"v":1,"saved":null,"saved":2}"#,
            r#"{"tracks":[]}"#,
            r#"{"v":1}"#,
            r#"{"v":1,"tracks":null}"#,
            r#"{"v":1,"tracks":[{"path":"abc","art":{"p":1}x}]}"#,
            r#"{"v":1,"tracks":[]}!"#,
        ] {
            assert!(Library::read_cache(text.as_bytes()).is_none(), "{text}");
        }
    }
}
