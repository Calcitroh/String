//! Compact persistent store for local audio analysis (`<data>\audio-brain.json`):
//! caches Discogs-EffNet top styles and L2-normalized 1280-dim sound fingerprints (i8 quantized,
//! ~1.3 KB/song) keyed by file path, size, and mtime so unchanged files are never re-analyzed.

use crate::snapshot_map::SnapshotMap;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde::{Deserialize, Deserializer, Serialize, Serializer, de::MapAccess, ser::SerializeMap};
use std::{
    borrow::Cow,
    collections::HashMap,
    fmt,
    fs::{self, File},
    io::{self, BufWriter, Read, Seek},
    path::Path,
    sync::Arc,
};

const FILE: &str = "audio-brain.json";
/// Where a file String couldn't make sense of is put aside (replacing an older one), so a new one can start.
const DAMAGED: &str = "audio-brain-damaged.json";
pub const EMBEDDING_DIM: usize = 1280;

#[derive(Debug, Clone, PartialEq)]
pub struct AudioProfile {
    pub size: u64,
    pub mtime: i64,
    /// Top cleaned style/genre names (max 3), strongest first.
    pub genres: Vec<String>,
    /// Raw top Discogs styles with confidence scores (`0.0..=1.0`).
    pub styles: Vec<(String, f32)>,
    /// L2-normalized 1280-dim embedding quantized to `i8` (`-127..=127`).
    pub embedding: Vec<i8>,
}

type Profiles = HashMap<String, Arc<AudioProfile>>;
type SharedProfiles = SnapshotMap<Arc<AudioProfile>>;

#[derive(Deserialize)]
struct DiskFile {
    v: u32,
    #[serde(deserialize_with = "read_profiles")]
    songs: Profiles,
}

#[derive(Serialize)]
struct Saved<'a> {
    v: u32,
    #[serde(serialize_with = "write_profiles")]
    songs: &'a SharedProfiles,
}

#[derive(Serialize, Deserialize)]
struct DiskProfile<'a> {
    size: u64,
    mtime: i64,
    #[serde(deserialize_with = "crate::short_list::read_cow")]
    genres: Cow<'a, [String]>,
    #[serde(default, deserialize_with = "crate::short_list::read_cow")]
    styles: Cow<'a, [(String, f32)]>,
    #[serde(borrow)]
    emb: Cow<'a, str>,
}

/// Decode each entry directly into the final table. The unescaped base64
/// usually points into the source JSON and never needs its own string.
fn read_profiles<'de, D: Deserializer<'de>>(d: D) -> Result<Profiles, D::Error> {
    let mut songs = Profiles::new();
    d.deserialize_map(AddProfiles(&mut songs))?;
    Ok(songs)
}

struct AddProfiles<'a>(&'a mut Profiles);

/// The usual fingerprint has one padding byte. Rounding its buffer up
/// from 1280 to 1281 puts every song into a larger allocation class.
/// Let the same decoder validate the content and all padding rules.
fn decode_fingerprint(text: &str) -> Option<Vec<i8>> {
    let padding = usize::from(text.ends_with('=')) + usize::from(text.ends_with("=="));
    let len = base64::decoded_len_estimate(text.len()).saturating_sub(padding);
    let mut bytes = vec![0; len];
    let written = STANDARD.decode_slice(text, &mut bytes).ok()?;
    bytes.truncate(written);
    Some(bytes.into_iter().map(|b| b as i8).collect())
}

impl<'de> serde::de::Visitor<'de> for AddProfiles<'_> {
    type Value = ();
    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("song ids mapped to audio profiles")
    }
    fn visit_map<M: MapAccess<'de>>(self, mut map: M) -> Result<(), M::Error> {
        let songs = self.0;
        while let Some((id, p)) = map.next_entry::<String, DiskProfile<'de>>()? {
            let Some(embedding) = decode_fingerprint(&p.emb) else {
                // Duplicate keys have last-entry semantics even when the
                // final fingerprint is invalid and must be skipped.
                songs.remove(&id);
                continue;
            };
            songs.insert(
                id,
                Arc::new(AudioProfile {
                    size: p.size,
                    mtime: p.mtime,
                    genres: p.genres.into_owned(),
                    styles: p.styles.into_owned(),
                    embedding,
                }),
            );
        }
        Ok(())
    }
}

/// Fast path for large files in String's own compact v1 layout. Give
/// serde_json complete maps, replacing only a comma between entries with
/// the two map boundaries. The same visitor sees entries in file order.
/// A bad split (even inside a string), older formatting or an oversized
/// record falls back to parsing the original file before judging damage.
fn read_chunks(file: &mut impl Read, chunk: usize) -> io::Result<Option<DiskFile>> {
    const PREFIX: &[u8] = br#"{"v":1,"songs":"#;
    let mut header = [0; PREFIX.len()];
    file.read_exact(&mut header)?;
    if header != PREFIX {
        return Ok(None);
    }
    let mut block = Vec::with_capacity(chunk + 1);
    let mut songs = Profiles::new();
    loop {
        let space = chunk - block.len();
        (&mut *file).take(space as u64).read_to_end(&mut block)?;
        let last = block.len() < chunk;
        if !block.starts_with(b"{\"") {
            return Ok(None);
        }
        let end = if last {
            if !block.ends_with(b"}}") {
                return Ok(None);
            }
            block.len() - 1
        } else {
            let Some(i) = block.windows(3).rposition(|w| w == b"},\"") else {
                return Ok(None);
            };
            block[i + 1] = b'}';
            i + 2
        };
        let mut json = serde_json::Deserializer::from_slice(&block[..end]);
        if json.deserialize_map(AddProfiles(&mut songs)).is_err() || json.end().is_err() {
            return Ok(None);
        }
        if last {
            return Ok(Some(DiskFile { v: 1, songs }));
        }
        let remaining = block.len() - end;
        block.copy_within(end.., 1);
        block[0] = b'{';
        block.truncate(1 + remaining);
    }
}

fn read_file(path: &Path) -> io::Result<Option<DiskFile>> {
    const CHUNK: usize = 256 * 1024;
    let mut file = File::open(path)?;
    let size = file.metadata()?.len();
    if size > CHUNK as u64 {
        if let Some(disk) = read_chunks(&mut file, CHUNK)? {
            return Ok(Some(disk));
        }
        file.rewind()?;
    }
    let mut raw = Vec::new();
    file.read_to_end(&mut raw)?;
    Ok(serde_json::from_slice(&raw).ok())
}

/// Stream into the same v1 object, reusing one conversion buffer per save.
fn write_profiles<S: Serializer>(songs: &SharedProfiles, serializer: S) -> Result<S::Ok, S::Error> {
    let mut map = serializer.serialize_map(Some(songs.len()))?;
    let mut bytes = Vec::new();
    let mut emb = String::new();
    for (id, p) in songs.iter() {
        bytes.clear();
        bytes.extend(p.embedding.iter().map(|&v| v as u8));
        emb.clear();
        STANDARD.encode_string(&bytes, &mut emb);
        map.serialize_entry(
            id,
            &DiskProfile {
                size: p.size,
                mtime: p.mtime,
                genres: Cow::Borrowed(&p.genres),
                styles: Cow::Borrowed(&p.styles),
                emb: Cow::Borrowed(&emb),
            },
        )?;
    }
    map.end()
}

/// Saves and suggestions share the profile table without copying the paths.
#[derive(Clone, Default)]
pub struct AudioBrainStore {
    songs: SharedProfiles,
    revision: u64,
    genres_revision: u64,
    /// The saved file couldn't be read (another program had it, say): it is never written over this run.
    unreadable: bool,
}

impl AudioBrainStore {
    /// The saved analysis. A file that can't be made sense of is put aside as `audio-brain-damaged.json` and a new
    /// one starts; one that can't be read at all (or put aside) is left alone, and nothing is saved over it.
    pub fn load(data: &Path) -> Self {
        let mut out = Self::default();
        let path = data.join(FILE);
        let disk = match read_file(&path) {
            Ok(Some(disk)) if disk.v == 1 => disk,
            Ok(_) => {
                out.unreadable = fs::rename(&path, data.join(DAMAGED)).is_err();
                return out;
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => return out,
            Err(_) => {
                out.unreadable = true;
                return out;
            }
        };
        out.songs = disk.songs.into();
        out
    }

    pub fn get(&self, id: &str) -> Option<&AudioProfile> {
        self.songs.get(id).map(|p| p.as_ref())
    }

    pub fn is_fresh(&self, id: &str, size: u64, mtime: i64) -> bool {
        self.songs
            .get(id)
            .is_some_and(|p| p.size == size && p.mtime == mtime && !p.embedding.is_empty())
    }

    pub fn insert(&mut self, id: String, profile: AudioProfile) {
        if self.get(&id).map_or(&[][..], |old| &old.genres) != profile.genres {
            self.genres_revision += 1;
        }
        self.songs.insert(id, Arc::new(profile));
        self.revision += 1;
    }

    /// Replacing fingerprints or styles may leave every genre unchanged.
    pub fn genres_revision(&self) -> u64 {
        self.genres_revision
    }

    pub fn len(&self) -> usize {
        self.songs.len()
    }

    pub fn is_empty(&self) -> bool {
        self.songs.is_empty()
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Whether the saved file couldn't be read, so `save` refuses to replace it.
    pub fn unreadable(&self) -> bool {
        self.unreadable
    }

    pub fn iter(&self) -> impl Iterator<Item = (&String, &AudioProfile)> {
        self.songs.iter().map(|(id, p)| (id, p.as_ref()))
    }

    /// Writes `audio-brain.json` through a temporary file that reaches the disk before it takes the saved one's
    /// place. One save at a time: the temporary name is fixed.
    pub fn save(&self, data: &Path) -> io::Result<()> {
        if self.unreadable {
            return Err(io::Error::other(format!(
                "{FILE} couldn't be read when String opened, so it isn't written over; restart String to try again"
            )));
        }
        let disk = Saved {
            v: 1,
            songs: &self.songs,
        };
        let tmp = data.join(format!("{FILE}.tmp"));
        let written = File::create(&tmp).and_then(|file| {
            let mut out = BufWriter::with_capacity(64 * 1024, file);
            serde_json::to_writer(&mut out, &disk).map_err(io::Error::other)?;
            out.into_inner().map_err(|e| e.into_error())?.sync_all()
        });
        if let Err(e) = written.and_then(|()| fs::rename(&tmp, data.join(FILE))) {
            let _ = fs::remove_file(&tmp);
            return Err(e);
        }
        Ok(())
    }
}

/// Quantize an `f32` embedding vector to L2-normalized `i8` (`-127..=127`).
pub fn quantize_embedding(vec: &[f32]) -> Vec<i8> {
    let max_abs = vec.iter().fold(0.0_f32, |m, &v| m.max(v.abs()));
    if max_abs <= 1e-12 {
        return vec![0; vec.len()];
    }
    let scale = 127.0 / max_abs;
    vec.iter()
        .map(|&v| (v * scale).round().clamp(-127.0, 127.0) as i8)
        .collect()
}

/// Cosine similarity between two quantized embeddings in `[-1.0, 1.0]`.
pub fn cosine_similarity(a: &[i8], b: &[i8]) -> f32 {
    if a.is_empty() || a.len() != b.len() {
        return 0.0;
    }
    let mut dot = 0.0_f32;
    let mut na = 0.0_f32;
    let mut nb = 0.0_f32;
    for (&x, &y) in a.iter().zip(b.iter()) {
        let xf = x as f32;
        let yf = y as f32;
        dot += xf * yf;
        na += xf * xf;
        nb += yf * yf;
    }
    normalized(dot, na, nb)
}

fn normalized(dot: f32, na: f32, nb: f32) -> f32 {
    let denom = (na * nb).sqrt();
    if denom <= 1e-9 {
        0.0
    } else {
        (dot / denom).clamp(-1.0, 1.0)
    }
}

/// Precompute the length once per track, including the songs used as seeds.
/// For normal quantized vectors, integer products also let the compiler
/// vectorize the sum without reassociating floating-point operations.
#[derive(Clone, Copy)]
pub(crate) struct Fingerprint<'a> {
    values: &'a [i8],
    squares: Option<i32>,
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
fn wide_product(a: &[i8], b: &[i8]) -> i32 {
    product_scalar(a, b)
}

fn product(a: &[i8], b: &[i8]) -> i32 {
    #[cfg(target_arch = "x86_64")]
    if std::arch::is_x86_feature_detected!("avx2") {
        // SAFETY: The CPU and operating system support AVX2, tested above.
        return unsafe { wide_product(a, b) };
    }
    product_scalar(a, b)
}

#[inline(always)]
fn product_scalar(a: &[i8], b: &[i8]) -> i32 {
    a.iter()
        .zip(b)
        .map(|(&x, &y)| i32::from(x) * i32::from(y))
        .sum()
}

impl<'a> Fingerprint<'a> {
    pub fn new(values: &'a [i8]) -> Self {
        // One signed byte product is at most 128². Limit both the integer
        // accumulator and the exact integer range of the original f32 sum.
        let squares = (values.len() <= i32::MAX as usize / (128 * 128))
            .then(|| product(values, values))
            .filter(|&n| n <= 1 << 24);
        Self { values, squares }
    }

    pub fn similarity(self, other: Self) -> f32 {
        if self.values.len() != other.values.len() {
            return 0.;
        }
        let (Some(na), Some(nb)) = (self.squares, other.squares) else {
            return cosine_similarity(self.values, other.values);
        };
        // For every prefix, sum(|x*y|) <= (sum(x²)+sum(y²))/2. Thus each
        // intermediate sum is exact under the same bound, even with signs.
        let dot = product(self.values, other.values) as f32;
        normalized(dot, na as f32, nb as f32)
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    fn profile() -> AudioProfile {
        AudioProfile {
            size: 10,
            mtime: 20,
            genres: vec!["Ambient".into()],
            styles: vec![("Electronic---Ambient".into(), 0.5)],
            embedding: vec![1, -2, 3],
        }
    }

    #[test]
    fn repeated_comparisons_match_the_original_float_order_bit_for_bit() {
        let mut state = 177_u32;
        let mut value = || {
            state = state.wrapping_mul(1664525).wrapping_add(1013904223);
            (state >> 24) as i8
        };
        for n in [
            0, 1, 3, 17, 1023, 1024, 1025, 1279, 1280, 1281, 4096, 131071, 131072,
        ] {
            let a: Vec<_> = (0..n).map(|_| value()).collect();
            let b: Vec<_> = (0..n).map(|_| value()).collect();
            let dense = vec![-128; n];
            let silent = vec![0; n];
            for (left, right) in [
                (&a, &b),
                (&a, &a),
                (&a, &dense),
                (&dense, &dense),
                (&silent, &a),
            ] {
                let actual = Fingerprint::new(left).similarity(Fingerprint::new(right));
                let expected = cosine_similarity(left, right);
                assert_eq!(actual.to_bits(), expected.to_bits(), "length {n}");
            }
            if n <= 131071 {
                assert_eq!(product(&a, &b), product_scalar(&a, &b));
            }
        }
        assert_eq!(
            Fingerprint::new(&[3, 4]).similarity(Fingerprint::new(&[5])),
            0.
        );
        assert!(Fingerprint::new(&[-128; 1024]).squares.is_some());
        assert!(Fingerprint::new(&[-128; 1025]).squares.is_none());
    }

    #[test]
    fn a_save_reaches_its_place_and_leaves_no_temporary_file() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = AudioBrainStore::default();
        store.insert("a".into(), profile());
        store.clone().save(dir.path()).unwrap();
        assert_eq!(AudioBrainStore::load(dir.path()).get("a"), Some(&profile()));
        assert!(!dir.path().join(format!("{FILE}.tmp")).exists());
    }

    #[test]
    fn multiple_blocks_match_whole_file_even_for_repeated_ids() {
        let row = r#"{"size":2,"mtime":-4,"genres":["S\u00f3ul"],"emb":"Af4D"}"#;
        let mut raw = format!(r#"{{"v":1,"songs":{{"dup":{row},"erase":{row}"#);
        for i in 0..35 {
            raw.push_str(&format!(r#","música\\{i}":{row}"#));
        }
        raw.push_str(r#","dup":{"size":3,"mtime":0,"genres":[],"emb":"AA=="},"erase":{"size":9,"mtime":0,"genres":[],"emb":"?"}}}"#);
        let expected: DiskFile = serde_json::from_str(&raw).unwrap();
        for chunk in 155..321 {
            let parsed = read_chunks(&mut raw.as_bytes(), chunk)
                .unwrap()
                .expect("compact file");
            assert_eq!(parsed.songs, expected.songs);
        }
        for tail in ["", "} ", "},}}", "}}0", "}} trailing", "},\"more\":[]}"] {
            let invalid = format!("{}{tail}", &raw[..raw.len() - 2]);
            assert!(read_chunks(&mut invalid.as_bytes(), 256).unwrap().is_none());
        }
    }

    #[test]
    fn unusual_or_oversized_records_still_load_and_a_corrupt_tail_is_preserved() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE);
        let mut store = AudioBrainStore::default();
        let mut big = profile();
        big.genres = vec![r#"},"cue"#.repeat(50_000)];
        store.insert("song".into(), big.clone());
        store.save(dir.path()).unwrap();
        let mut raw = fs::read(&path).unwrap();
        assert!(
            read_chunks(&mut raw.as_slice(), 256 * 1024)
                .unwrap()
                .is_none()
        );
        assert_eq!(AudioBrainStore::load(dir.path()).get("song"), Some(&big));
        raw.insert(0, b' ');
        fs::write(&path, &raw).unwrap();
        assert_eq!(AudioBrainStore::load(dir.path()).get("song"), Some(&big));
        raw.pop();
        fs::write(&path, &raw).unwrap();
        assert!(AudioBrainStore::load(dir.path()).is_empty());
        assert_eq!(fs::read(dir.path().join(DAMAGED)).unwrap(), raw);
    }

    #[test]
    fn old_profiles_accept_escaped_text_omitted_styles_and_last_duplicate() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE);
        fs::write(
            &path,
            r#"{"v":1,"songs":{
            "dup":{"size":1,"mtime":0,"genres":[],"emb":"AA=="},
            "a\\b":{"size":2,"mtime":-4,"genres":["S\u00f3ul"],"emb":"\u0041f4D"},
            "dup":{"size":3,"mtime":0,"genres":[],"emb":"?"},
            "c":{"size":4,"mtime":0,"genres":[],"emb":"?"},
            "c":{"size":5,"mtime":0,"genres":[],"emb":"gH8="}
        }}"#,
        )
        .unwrap();
        let store = AudioBrainStore::load(dir.path());
        assert!(!store.unreadable() && !dir.path().join(DAMAGED).exists());
        assert_eq!(store.len(), 2);
        let a = store.get(r"a\b").unwrap();
        assert_eq!(a.genres, ["Sóul"]);
        assert_eq!(a.embedding, [1, -2, 3]);
        assert!(a.styles.is_empty());
        assert_eq!(store.get("c").unwrap().embedding, [-128, 127]);
        assert!(store.get("dup").is_none());
    }

    #[test]
    fn exact_buffers_accept_the_same_fingerprints_and_reject_bad_padding() {
        let data: Vec<_> = (0..=4096).map(|i| i as u8).collect();
        for size in (0..=130).chain([1279, 1280, 1281, 4096]) {
            let encoded = STANDARD.encode(&data[..size]);
            let decoded = decode_fingerprint(&encoded).unwrap();
            assert_eq!(decoded.len(), size);
            assert_eq!(decoded.capacity(), size);
            assert!(decoded.iter().zip(&data).all(|(a, b)| *a as u8 == *b));
            for broken in [
                format!("{encoded}="),
                format!("={encoded}"),
                format!("{encoded}!?"),
                encoded.trim_end_matches('=').to_owned(),
            ] {
                assert_eq!(
                    decode_fingerprint(&broken).is_some(),
                    STANDARD.decode(&broken).is_ok()
                );
            }
        }
    }

    #[test]
    fn mixed_lengths_keep_the_same_v1_wire_format_and_all_signed_bytes() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = AudioBrainStore::default();
        for n in [0, 1, 2, 3, 1280, 4099] {
            let mut p = profile();
            p.embedding = (0..n).map(|i| i as i8).collect();
            store.insert(format!("É\\track {n}"), p);
        }
        store.save(dir.path()).unwrap();
        let json: serde_json::Value =
            serde_json::from_slice(&fs::read(dir.path().join(FILE)).unwrap()).unwrap();
        let reloaded = AudioBrainStore::load(dir.path());
        assert_eq!(json["v"], 1);
        assert_eq!(json["songs"].as_object().unwrap().len(), store.len());
        for (id, p) in store.iter() {
            let emb = STANDARD.encode(p.embedding.iter().map(|&v| v as u8).collect::<Vec<_>>());
            assert_eq!(
                json["songs"][id],
                serde_json::json!({"size":10,"mtime":20,"genres":["Ambient"],"styles":[["Electronic---Ambient",0.5]],"emb":emb})
            );
            assert_eq!(reloaded.get(id), Some(p));
        }
    }

    #[test]
    fn saves_contain_each_profile_once_even_during_a_scan() {
        let mut live = AudioBrainStore::default();
        live.insert("a".into(), profile());
        let before = live.clone();
        let mut changed = profile();
        changed.size += 10;
        changed.embedding = vec![8, -3, 2];
        live.insert("a".into(), changed.clone());
        live.insert("b".into(), profile());
        assert_eq!(live.iter().count(), 2);
        assert_eq!(live.len(), 2);
        assert_eq!(before.revision(), 1);
        assert_eq!(live.revision(), 3);
        let dir = tempfile::tempdir().unwrap();
        before.save(dir.path()).unwrap();
        let saved = AudioBrainStore::load(dir.path());
        assert_eq!(saved.len(), 1);
        assert_eq!(saved.get("a"), Some(&profile()));
        live.save(dir.path()).unwrap();
        let saved = AudioBrainStore::load(dir.path());
        assert_eq!(saved.len(), 2);
        assert_eq!(saved.get("a"), Some(&changed));
        assert_eq!(saved.get("b"), Some(&profile()));
    }

    #[test]
    fn a_damaged_file_is_put_aside_not_written_over() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join(FILE), "{\"v\":1,\"songs\":{").unwrap();
        let mut store = AudioBrainStore::load(dir.path());
        assert!(store.is_empty() && !store.unreadable());
        assert_eq!(fs::read_to_string(dir.path().join(DAMAGED)).unwrap(), "{\"v\":1,\"songs\":{");
        store.insert("a".into(), profile());
        store.save(dir.path()).unwrap();
        assert_eq!(AudioBrainStore::load(dir.path()).len(), 1);
        assert_eq!(fs::read_to_string(dir.path().join(DAMAGED)).unwrap(), "{\"v\":1,\"songs\":{", "still kept");
    }

    #[test]
    #[cfg(windows)]
    fn a_file_that_cannot_be_read_is_never_replaced() {
        use std::os::windows::fs::OpenOptionsExt;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE);
        fs::write(&path, "kept").unwrap();
        // Another program holds it and lets nobody else in.
        let other = fs::OpenOptions::new().read(true).share_mode(0).open(&path).unwrap();
        let mut store = AudioBrainStore::load(dir.path());
        drop(other);
        assert!(store.unreadable());
        store.insert("a".into(), profile());
        assert!(store.save(dir.path()).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), "kept");
        assert!(!dir.path().join(DAMAGED).exists());
    }
}
