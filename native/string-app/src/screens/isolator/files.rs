use super::{Controls, Loaded};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::{BufWriter, Read, Write},
    os::windows::{
        fs::{FileExt, MetadataExt, OpenOptionsExt},
        process::CommandExt,
    },
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU32, Ordering},
    },
    time::Duration,
};
use string_audio::stems::{BLOCK, Binding, Frame, Mix, Processor, RATE, Stems, Store};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
const LIMIT: u64 = 2 * 1024 * 1024 * 1024;
const FRAME: u64 = 24;
fn key(file: &Path) -> Result<String> {
    let meta = file.metadata()?;
    let mut hash = Sha256::new();
    hash.update(b"String:htdemucs6:v1");
    hash.update(file.as_os_str().as_encoded_bytes());
    hash.update(meta.len().to_le_bytes());
    // Keep the existing bytes for normal dates. Old imports can have a
    // pre-1970 timestamp (including the Windows default date of 1601).
    let stamp = match meta.modified()?.duration_since(std::time::UNIX_EPOCH) {
        Ok(d) => d.as_nanos() as i128,
        Err(before) => -(before.duration().as_nanos() as i128),
    };
    hash.update(stamp.to_le_bytes());
    Ok(hash.finalize().iter().map(|v| format!("{v:02x}")).collect())
}
pub fn write_mix(path: &Path, controls: &Controls) -> Result<()> {
    let mut tmp = tempfile::NamedTempFile::new_in(path.parent().unwrap())?;
    serde_json::to_writer(tmp.as_file_mut(), controls)?;
    tmp.persist(path)?;
    Ok(())
}
// Windows closes this exclusive marker even when the player is terminated.
// The marker is created before any output, so a concurrent sweep cannot
// mistake a starting job for an abandoned one.
const JOB: &str = "string-job-";
const MARKER: &str = ".string-4-work";
struct Scratch {
    // Fields drop in declaration order. Release the handle before the directory.
    _owner: File,
    dir: tempfile::TempDir,
}
impl Scratch {
    fn new(parent: &Path) -> Result<Self> {
        let dir = tempfile::Builder::new().prefix(JOB).tempdir_in(parent)?;
        let owner = File::options()
            .write(true)
            .create_new(true)
            .share_mode(0)
            .open(dir.path().join(MARKER))?;
        Ok(Self { _owner: owner, dir })
    }
}

fn sweep(parent: &Path) {
    let Ok(entries) = fs::read_dir(parent) else {
        return;
    };
    for entry in entries.flatten() {
        if !entry.file_name().to_string_lossy().starts_with(JOB) {
            continue;
        }
        let dir = entry.path();
        // Never follow a junction or symlink, or recursively delete a folder.
        if !fs::symlink_metadata(&dir).is_ok_and(|m| m.is_dir() && m.file_attributes() & 0x400 == 0)
        {
            continue;
        }
        let marker = dir.join(MARKER);
        if !fs::symlink_metadata(&marker)
            .is_ok_and(|m| m.is_file() && m.len() == 0 && m.file_attributes() & 0x400 == 0)
        {
            continue;
        }
        let Ok(claim) = File::options().read(true).share_mode(0).open(&marker) else {
            continue;
        };
        let mut done = true;
        for part in ["split.tmp", "progress", "worker.log", "mix.tmp"] {
            if let Err(e) = fs::remove_file(dir.join(part))
                && e.kind() != std::io::ErrorKind::NotFound
            {
                done = false;
            }
        }
        drop(claim);
        if done && fs::remove_file(marker).is_ok() {
            let _ = fs::remove_dir(dir);
        }
    }
}

/// Readers only (FILE_SHARE_READ | FILE_SHARE_DELETE): while String holds a checked split,
/// nothing can write to it, and a job's split can still be renamed into the cache.
const READERS: u32 = 1 | 4;
/// Frames per meter reading (23 ms).
pub(super) const METER: usize = 1024;

/// A split whose checksum matched, still open so its bytes can't change underneath.
struct Verified {
    file: File,
    frames: usize,
    /// CRC32 of each block, checked again every time the block is read.
    crcs: Vec<u32>,
    levels: Vec<[f32; 6]>,
}
impl Verified {
    /// Plays from the checked file instead of memory. An uncached split keeps its job
    /// folder (and the marker that keeps `sweep` away) until the stems are let go.
    fn stream(self, job: Option<Scratch>) -> Result<(Arc<Stems>, Vec<[f32; 6]>)> {
        let frames = self.frames;
        let split = Split {
            file: self.file,
            frames,
            crcs: self.crcs,
            _job: job,
        };
        Ok((Arc::new(Stems::stream(frames, Arc::new(split))?), self.levels))
    }
}

/// The blocks of a checked split, read where they lie in its file.
struct Split {
    file: File,
    frames: usize,
    crcs: Vec<u32>,
    // Fields drop in declaration order: the file closes before its folder goes.
    _job: Option<Scratch>,
}
impl Store for Split {
    fn read_block(&self, index: usize, out: &mut [Frame]) -> std::io::Result<()> {
        let crc = self.crcs.get(index).copied();
        let size = self
            .frames
            .saturating_sub(index.saturating_mul(BLOCK))
            .min(BLOCK);
        let (Some(crc), true) = (crc, out.len() == size) else {
            return Err(std::io::Error::other("No such block"));
        };
        let bytes: &mut [u8] = bytemuck::cast_slice_mut(out);
        let start = 8 + (index * BLOCK) as u64 * FRAME;
        let mut done = 0;
        while done < bytes.len() {
            match self.file.seek_read(&mut bytes[done..], start + done as u64)? {
                0 => return Err(std::io::ErrorKind::UnexpectedEof.into()),
                n => done += n,
            }
        }
        if crc32fast::hash(bytes) != crc {
            return Err(std::io::Error::other("Cached audio is damaged"));
        }
        Ok(())
    }
}

/// Each stem's mean energy (both channels, full scale 1) over `frames`, for the meter.
fn energy(frames: &[Frame]) -> [f32; 6] {
    let mut sum = [0i64; 12];
    for f in frames {
        for (s, &v) in sum.iter_mut().zip(f) {
            *s += v as i64 * v as i64;
        }
    }
    let scale = 1. / (32768f64 * 32768. * frames.len().max(1) as f64);
    std::array::from_fn(|i| ((sum[2 * i] + sum[2 * i + 1]) as f64 * scale) as f32)
}
/// The meter's summary of a split held in memory.
pub(super) fn summary(frames: &[Frame]) -> Vec<[f32; 6]> {
    frames.chunks(METER).map(energy).collect()
}

/// Every frame of a split, read through the same checks as playback (tests only).
#[cfg(test)]
fn read(path: &Path) -> Result<Vec<Frame>> {
    let found = read_audio(path, &Progress::default())?;
    let frames = found.frames;
    let split = Split {
        file: found.file,
        frames,
        crcs: found.crcs,
        _job: None,
    };
    let mut audio = vec![[0i16; 12]; frames];
    for (index, block) in audio.chunks_mut(BLOCK).enumerate() {
        split.read_block(index, block)?;
    }
    Ok(audio)
}
/// Checks a split's SHA-256 a block at a time, without holding the audio in memory, and
/// keeps it open for playback.
fn read_audio(path: &Path, progress: &Progress) -> Result<Verified> {
    let mut file = File::options()
        .read(true)
        .share_mode(READERS)
        .open(path)?;
    let n = file.metadata()?.len();
    if n <= 40 || (n - 40) % FRAME != 0 || (n - 40) / FRAME > 12 * 60 * RATE as u64 {
        return Err("Incomplete separation".into());
    }
    let mut header = [0; 8];
    file.read_exact(&mut header)?;
    if &header != b"STR6PCM1" {
        return Err("Unknown separation format".into());
    }
    let frames = ((n - 40) / FRAME) as usize;
    let mut digest = Sha256::new();
    let mut crcs = Vec::with_capacity(frames.div_ceil(BLOCK));
    let mut levels = Vec::with_capacity(frames.div_ceil(METER));
    let mut block = vec![[0i16; 12]; BLOCK];
    for first in (0..frames).step_by(BLOCK) {
        if progress.cancel.load(Ordering::Relaxed) {
            return Err("Separation canceled".into());
        }
        let part = &mut block[..(frames - first).min(BLOCK)];
        let bytes: &mut [u8] = bytemuck::cast_slice_mut(&mut *part);
        file.read_exact(bytes)?;
        digest.update(&*bytes);
        crcs.push(crc32fast::hash(bytes));
        levels.extend(part.chunks(METER).map(energy));
    }
    let mut checksum = [0u8; 32];
    file.read_exact(&mut checksum)?;
    if digest.finalize()[..] != checksum {
        return Err("Cached audio is damaged".into());
    }
    Ok(Verified {
        file,
        frames,
        crcs,
        levels,
    })
}
#[derive(Default)]
pub struct Progress {
    pub percent: AtomicU32,
    pub cancel: AtomicBool,
    pub estimated_frames: u64,
}
impl Progress {
    pub(super) fn update(&self, done: u64, total: u64) {
        let length = if total > 0 {
            total
        } else {
            self.estimated_frames
        };
        // A completed file is only ready after the player verifies its checksum.
        let percent = if length > 0 {
            (done.saturating_mul(100) / length).min(99) as u32
        } else {
            u32::MAX
        };
        self.percent.store(percent, Ordering::Relaxed);
    }
}
pub fn load(
    source: &Path,
    folder: &Path,
    create: bool,
    progress: &Progress,
) -> Result<Option<Loaded>> {
    let cancelled = || progress.cancel.load(Ordering::Relaxed);
    if cancelled() {
        return Ok(None);
    }
    let fingerprint = key(source)?;
    let cache = folder.join("cache");
    fs::create_dir_all(&cache)?;
    sweep(&cache);
    sweep(&folder.join("Exports"));
    let target = cache.join(format!("{fingerprint}.s6"));
    let settings = folder.join(format!("{fingerprint}.json"));
    let controls = fs::metadata(&settings)
        .ok()
        .filter(|m| m.len() <= 16 * 1024)
        .and_then(|_| fs::read(&settings).ok())
        .and_then(|bytes| serde_json::from_slice::<Controls>(&bytes).ok())
        .filter(|c| c.valid());
    let loaded = |(frames, levels): (Arc<Stems>, Vec<[f32; 6]>), cached| {
        Some(Loaded {
            frames,
            levels,
            settings: settings.clone(),
            cached,
            controls: controls.clone(),
        })
    };
    if let Ok(found) = read_audio(&target, progress) {
        if cancelled() {
            return Ok(None);
        }
        if key(source)? != fingerprint {
            return Err("Song changed while loading its split.".into());
        }
        return Ok(loaded(found.stream(None)?, true));
    }
    if !create || cancelled() {
        return Ok(None);
    }
    #[cfg(not(test))]
    let assets = std::env::current_exe()?.parent().unwrap().join("isolator");
    #[cfg(test)]
    let assets = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/isolator");
    let worker = assets.join("string-stems.exe");
    if !worker.is_file() {
        return Err("The local Isolator engine is missing.".into());
    }
    let working = Scratch::new(&cache)?;
    let work = working.dir.path();
    let log = work.join("worker.log");
    let mut child = Command::new(worker)
        .arg(source)
        .arg(&assets)
        .arg(work)
        .env("STRING_PARENT_PIPE", "1")
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(File::create(&log)?)
        .creation_flags(0x08000000)
        .spawn()?;
    loop {
        if progress.cancel.load(Ordering::Relaxed) {
            let _ = child.kill();
            let _ = child.wait();
            return Ok(None);
        }
        if let Some(status) = child.try_wait()? {
            if !status.success() {
                let log = fs::read_to_string(&log).unwrap_or_default();
                return Err(if log.contains("12 minutes") {
                    "Choose a song under 12 minutes."
                } else if log.contains("memory limit") {
                    "Could not set the safe memory limit."
                } else if log.contains("Cannot load ONNX Runtime") {
                    "Check the Microsoft Visual C++ v14 x64 runtime."
                } else if log.contains("verification") {
                    "The local model needs repair."
                } else {
                    "Separation stopped. Try another local song."
                }
                .into());
            }
            break;
        }
        if let Ok(prog) = fs::read_to_string(work.join("progress")) {
            let mut nums = prog
                .split_whitespace()
                .filter_map(|s| s.parse::<u64>().ok());
            if let (Some(t), Some(total)) = (nums.next(), nums.next()) {
                progress.update(t, total);
            }
        }
        std::thread::sleep(Duration::from_millis(140));
    }
    if key(source)? != fingerprint {
        return Err("Song changed during separation. Try again.".into());
    }
    let split = work.join("split.tmp");
    if cancelled() {
        return Ok(None);
    }
    let found = read_audio(&split, progress)?;
    if cancelled() {
        return Ok(None);
    }
    let usage: u64 = fs::read_dir(&cache)?
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "s6"))
        .filter_map(|e| e.metadata().ok())
        .map(|m| m.len())
        .sum();
    // Never evict or overwrite another mix. When full, the song is still usable in this session.
    let replaced = target.metadata().map_or(0, |m| m.len());
    let cached = usage
        .saturating_sub(replaced)
        .saturating_add(split.metadata()?.len())
        <= LIMIT
        && !cancelled()
        && fs::rename(&split, &target).is_ok();
    Ok(loaded(finish(found, working, cached)?, cached))
}
/// Streams a checked split. Moved into the cache, it no longer needs its job folder. Left in
/// the job folder (cache full), it keeps the folder, and its marker, until it's let go.
fn finish(
    found: Verified,
    working: Scratch,
    cached: bool,
) -> Result<(Arc<Stems>, Vec<[f32; 6]>)> {
    if cached {
        drop(working);
        found.stream(None)
    } else {
        found.stream(Some(working))
    }
}

pub fn export(
    folder: &Path,
    name: &str,
    frames: Arc<Stems>,
    mix: Mix,
    source: Option<(&Path, &Path)>,
) -> Result<PathBuf> {
    let dir = folder.join("Exports");
    fs::create_dir_all(&dir)?;
    let safe: String = name
        .chars()
        .filter(|c| !c.is_control() && !r#"<>:"/\|?*"#.contains(*c))
        .take(70)
        .collect();
    sweep(&dir);
    let working = Scratch::new(&dir)?;
    let mut temp = tempfile::Builder::new()
        .prefix("mix.tmp")
        .rand_bytes(0)
        .tempfile_in(working.dir.path())?;
    let n = frames.len();
    let mut dsp = Processor::new(Binding {
        key: 0,
        frames: frames.clone(),
        mix,
    });
    {
        let mut writer = BufWriter::new(temp.as_file_mut());
        let bytes = (n * 4) as u32;
        writer.write_all(b"RIFF")?;
        writer.write_all(&(36 + bytes).to_le_bytes())?;
        writer.write_all(b"WAVEfmt \x10\0\0\0\x01\0\x02\0")?;
        writer.write_all(&RATE.to_le_bytes())?;
        writer.write_all(&(4 * RATE).to_le_bytes())?;
        writer.write_all(b"\x04\0\x10\0data")?;
        writer.write_all(&bytes.to_le_bytes())?;
        let mut sample = |v: f32| writer.write_all(&((v * 32768.).round() as i16).to_le_bytes());
        if mix.original {
            // Neutral playback bypasses separation. Export the same recording
            // rather than a sum of six estimates with separation artifacts.
            let (file, settings) = source.ok_or("Original song unavailable")?;
            let fingerprint = key(file)?;
            if settings.file_stem().and_then(|s| s.to_str()) != Some(fingerprint.as_str()) {
                return Err("The recording changed. Load the song again.".into());
            }
            let mut input = string_audio::Stream::open(file, RATE)?;
            let mut block = [0f32; 8192];
            let mut left = n;
            while left > 0 {
                let count = input.read(&mut block[..2 * left.min(4096)])?;
                if count == 0 {
                    return Err("Original recording ended early. Load the song again.".into());
                }
                for &v in &block[..count * 2] {
                    sample(v)?;
                }
                left -= count;
            }
            if key(file)? != fingerprint {
                return Err("Song changed while exporting.".into());
            }
        } else {
            // A block at a time, through the same checks as playback.
            let mut block = vec![[0i16; 12]; BLOCK];
            for index in 0..n.div_ceil(BLOCK) {
                let count = frames.read_block(index, &mut block)?;
                for frame in &block[..count] {
                    for v in dsp.export_frame(frame) {
                        sample(v)?;
                    }
                }
            }
        }
        writer.flush()?;
    }
    let path = dir.join(format!(
        "String - {} - {}.wav",
        safe.trim(),
        chrono::Local::now().format("%Y%m%d-%H%M%S-%3f")
    ));
    temp.persist_noclobber(&path)?;
    Ok(path)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn interrupted_jobs_are_cleaned_without_touching_live_or_finished_files() {
        let root = tempfile::tempdir().unwrap();
        for name in ["Exports", "cache"] {
            let parent = root.path().join(name);
            fs::create_dir(&parent).unwrap();
            let live = Scratch::new(&parent).unwrap();
            let abandoned = Scratch::new(&parent).unwrap();
            let old = abandoned.dir.keep();
            let other = parent.join("string-job-unmarked");
            fs::create_dir(&other).unwrap();
            for dir in [live.dir.path(), &old, &other] {
                for part in ["split.tmp", "mix.tmp", "progress", "worker.log"] {
                    fs::write(dir.join(part), b"partial").unwrap();
                }
            }
            let kept = parent.join("finished.wav");
            fs::write(&kept, b"final").unwrap();
            sweep(&parent);
            assert!(old.join("mix.tmp").exists());
            drop(abandoned._owner);
            sweep(&parent);
            assert!(!old.exists());
            assert!(live.dir.path().join("split.tmp").is_file());
            assert!(other.join("mix.tmp").is_file());
            assert_eq!(fs::read(&kept).unwrap(), b"final");
            let mixed = Scratch::new(&parent).unwrap();
            let dir = mixed.dir.keep();
            fs::write(dir.join("unrelated"), b"untouched").unwrap();
            drop(mixed._owner);
            sweep(&parent);
            assert_eq!(fs::read(dir.join("unrelated")).unwrap(), b"untouched");
        }
    }
    #[test]
    fn audit42_cancelled_cache_hit_cannot_apply_audio() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("fixture.wav");
        fs::write(&source, b"fake identity").unwrap();
        let cache = dir.path().join("cache");
        fs::create_dir_all(&cache).unwrap();
        let mut bytes = b"STR6PCM1".to_vec();
        bytes.extend([1u8; 24]);
        bytes.extend_from_slice(&Sha256::digest(&bytes[8..]));
        fs::write(cache.join(format!("{}.s6", key(&source).unwrap())), bytes).unwrap();
        let p = Progress::default();
        p.cancel.store(true, Ordering::Relaxed);
        assert!(load(&source, dir.path(), false, &p).unwrap().is_none());
    }
    #[test]
    fn audit42_pre_epoch_tracks_have_a_stable_fingerprint() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("old.wav");
        let f = fs::File::create(&file).unwrap();
        f.set_modified(std::time::UNIX_EPOCH - Duration::from_secs(5))
            .unwrap();
        let old = key(&file).unwrap();
        f.set_modified(std::time::UNIX_EPOCH + Duration::from_secs(5))
            .unwrap();
        assert_ne!(old, key(&file).unwrap());
    }
    #[test]
    fn progress_tracks_worker_and_falls_back_to_song_length() {
        let p = Progress {
            estimated_frames: 200,
            ..Default::default()
        };
        for (done, total, expected) in [
            (0, 400, 0),
            (40, 400, 10),
            (80, 0, 40),
            (200, 200, 99),
            (220, 200, 99),
        ] {
            p.update(done, total);
            assert_eq!(p.percent.load(Ordering::Relaxed), expected);
        }
    }
    #[test]
    #[ignore = "Requires the bundled CPU model and a generated 18s test file"]
    fn local_worker_round_trip() {
        let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../probe.wav");
        let dir = tempfile::tempdir().unwrap();
        let canceled = Progress::default();
        canceled.cancel.store(true, Ordering::Relaxed);
        assert!(
            load(&source, dir.path(), true, &canceled)
                .unwrap()
                .is_none()
        );
        // An already canceled request must leave the entire workspace untouched.
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
        let progress = Progress::default();
        assert!(
            load(&source, dir.path(), false, &progress)
                .unwrap()
                .is_none()
        );
        let begin = std::time::Instant::now();
        let l = load(&source, dir.path(), true, &progress).unwrap().unwrap();
        assert_eq!(l.frames.len(), 18 * 44100);
        assert!(l.cached);
        let frames = all(&l.frames);
        let energy: [i64; 6] = std::array::from_fn(|n| {
            frames
                .iter()
                .map(|f| (f[2 * n] as i64).abs() + (f[2 * n + 1] as i64).abs())
                .sum()
        });
        assert!(energy.iter().all(|&x| x > 0));
        println!("CPU split {:?}, energy {:?}", begin.elapsed(), energy);
        let mut c = Controls::default();
        let i = energy.iter().enumerate().max_by_key(|p| p.1).unwrap().0;
        c.focus(i);
        write_mix(&l.settings, &c).unwrap();
        let then = std::time::Instant::now();
        let again = load(&source, dir.path(), false, &progress)
            .unwrap()
            .unwrap();
        println!("Cache hit {:?}", then.elapsed());
        assert_eq!(again.controls.as_ref(), Some(&c));
        assert_eq!(frames, all(&again.frames));
        let wav = export(dir.path(), "CPU test", again.frames, c.mix(false), None).unwrap();
        let mut stream = string_audio::Stream::open(&wav, RATE).unwrap();
        let mut data = vec![0.; 18 * 44100 * 2];
        assert_eq!(stream.read(&mut data).unwrap(), 18 * 44100);
        assert!(data.iter().any(|v| v.abs() > 0.001));
        assert!(data.iter().all(|v| v.is_finite() && v.abs() <= 1.));
    }
    #[test]
    fn audit42_neutral_export_uses_the_original_even_if_stems_are_silent() {
        let dir = tempfile::tempdir().unwrap();
        let mut frame = [0i16; 12];
        frame[0] = 2500;
        frame[1] = -1723;
        let original = export(
            dir.path(),
            "fixture",
            Arc::new(Stems::from(vec![frame; 44100])),
            Mix::default(),
            None,
        )
        .unwrap();
        let settings = dir.path().join(format!("{}.json", key(&original).unwrap()));
        let frames = Arc::new(Stems::from(vec![[0i16; 12]; 44100]));
        let neutral = Controls::default().mix(false);
        let out = export(
            dir.path(),
            "neutral",
            frames.clone(),
            neutral,
            Some((&original, &settings)),
        )
        .unwrap();
        assert_eq!(fs::read(&original).unwrap(), fs::read(out).unwrap());
        assert!(
            export(
                dir.path(),
                "changed",
                frames,
                neutral,
                Some((&original, Path::new("other.json")))
            )
            .is_err()
        );
    }
    #[test]
    fn export_only_selected_stereo_stem_and_reject_bad_cache() {
        let dir = tempfile::tempdir().unwrap();
        let mut frame = [0i16; 12];
        frame[0] = -4000;
        frame[6] = 12000;
        frame[7] = 3000;
        let mut mix = Mix {
            levels: [0.; 12],
            ..Default::default()
        };
        mix.levels[6] = 1.;
        mix.levels[7] = 1.;
        let path = export(
            dir.path(),
            "a/b:?",
            Arc::new(Stems::from(vec![frame; 44100])),
            mix,
            None,
        )
        .unwrap();
        let wav = fs::read(&path).unwrap();
        assert_eq!(wav.len(), 44 + 176400);
        assert_eq!(i16::from_le_bytes([wav[44], wav[45]]), 12000);
        assert_eq!(i16::from_le_bytes([wav[46], wav[47]]), 3000);
        assert!(read(&path).is_err());
        let file = dir.path().join("check.s6");
        let mut b = b"STR6PCM1".to_vec();
        b.extend_from_slice(bytemuck::bytes_of(&frame));
        b.extend_from_slice(&Sha256::digest(&b[8..]));
        fs::write(&file, &b).unwrap();
        assert_eq!(read(&file).unwrap()[0], frame);
        b[10] ^= 1;
        fs::write(&file, b).unwrap();
        assert!(read(&file).is_err());
    }

    /// Every frame of a split, read back block by block.
    fn all(stems: &Stems) -> Vec<Frame> {
        let mut audio = vec![[0i16; 12]; stems.len()];
        for (index, block) in audio.chunks_mut(BLOCK).enumerate() {
            assert_eq!(stems.read_block(index, block).unwrap(), block.len());
        }
        audio
    }
    /// A split file in the cache's format (the same as String 4.0.2 writes and reads).
    fn split_file(path: &Path, audio: &[Frame]) {
        let mut bytes = b"STR6PCM1".to_vec();
        bytes.extend_from_slice(bytemuck::cast_slice(audio));
        let sum = Sha256::digest(&bytes[8..]);
        bytes.extend_from_slice(&sum);
        fs::write(path, bytes).unwrap();
    }
    fn noise(len: usize) -> Vec<Frame> {
        let mut x = 0x2545_f491_4f6c_dd1du64;
        (0..len)
            .map(|_| {
                std::array::from_fn(|_| {
                    x ^= x << 13;
                    x ^= x >> 7;
                    x ^= x << 17;
                    x as i16
                })
            })
            .collect()
    }
    /// Waits until the reader thread has closed `path` after its stems were let go.
    fn released(path: &Path) {
        let begin = std::time::Instant::now();
        while File::options().write(true).open(path).is_err() {
            assert!(
                begin.elapsed() < Duration::from_secs(20),
                "the split stayed open"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    }
    #[test]
    fn a_cached_split_streams_its_frames_and_cant_be_rewritten_while_held() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("song.wav");
        fs::write(&source, b"song identity").unwrap();
        let cache = dir.path().join("cache");
        fs::create_dir_all(&cache).unwrap();
        let audio = noise(2 * BLOCK + 777);
        let target = cache.join(format!("{}.s6", key(&source).unwrap()));
        split_file(&target, &audio);
        let l = load(&source, dir.path(), false, &Progress::default())
            .unwrap()
            .unwrap();
        assert!(l.cached);
        assert_eq!(l.frames.len(), audio.len());
        assert_eq!(all(&l.frames), audio);
        assert_eq!(l.levels, summary(&audio));
        // Checked bytes stay the checked bytes: no writer while it's held, readers welcome.
        assert!(File::options().write(true).open(&target).is_err());
        assert!(File::open(&target).is_ok());
        drop(l);
        released(&target);
    }
    #[test]
    fn a_block_that_changes_after_the_check_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("split.s6");
        let audio = noise(BLOCK + 5);
        split_file(&path, &audio);
        let mut found = read_audio(&path, &Progress::default()).unwrap();
        // As if block 1 read back differently from what the checksum covered.
        found.crcs[1] ^= 1;
        let (stems, _) = found.stream(None).unwrap();
        let mut block = vec![[0i16; 12]; BLOCK];
        assert_eq!(stems.read_block(0, &mut block).unwrap(), BLOCK);
        assert_eq!(&block[..], &audio[..BLOCK]);
        assert!(stems.read_block(1, &mut block).is_err());
        stems.prefetch(0);
        let begin = std::time::Instant::now();
        while !stems.failed() {
            assert!(begin.elapsed() < Duration::from_secs(20), "never refused");
            std::thread::sleep(Duration::from_millis(1));
        }
        drop(stems);
        released(&path);
    }
    #[test]
    fn export_streams_the_same_wav_as_from_memory() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("split.s6");
        let audio = noise(2 * BLOCK + 99);
        split_file(&path, &audio);
        let (streamed, _) = read_audio(&path, &Progress::default())
            .unwrap()
            .stream(None)
            .unwrap();
        let mix = Mix {
            eq: [1.5, 0.8, 1.2],
            width: 1.4,
            space: 0.5,
            ..Default::default()
        };
        let a = export(dir.path(), "streamed", streamed, mix, None).unwrap();
        let memory = Arc::new(Stems::from(audio.clone()));
        let b = export(dir.path(), "memory", memory, mix, None).unwrap();
        let (a, b) = (fs::read(a).unwrap(), fs::read(b).unwrap());
        assert_eq!(a.len(), 44 + audio.len() * 4);
        assert_eq!(a, b);
        // Frame by frame through one processor, as String 4.0.2 exported.
        let mut dsp = Processor::new(Binding {
            key: 0,
            frames: Arc::new(Stems::from(Vec::new())),
            mix,
        });
        let expected: Vec<u8> = audio
            .iter()
            .flat_map(|f| dsp.export_frame(f))
            .flat_map(|v| ((v * 32768.).round() as i16).to_le_bytes())
            .collect();
        assert_eq!(&a[44..], &expected[..]);
        released(&path);
    }
    #[test]
    fn an_uncached_split_keeps_its_job_folder_until_it_is_let_go() {
        let root = tempfile::tempdir().unwrap();
        let cache = root.path().join("cache");
        fs::create_dir(&cache).unwrap();
        let audio = noise(BLOCK + 3);
        // Cache full: the split stays in its job folder for this session.
        let working = Scratch::new(&cache).unwrap();
        let job = working.dir.path().to_owned();
        let split = job.join("split.tmp");
        split_file(&split, &audio);
        let found = read_audio(&split, &Progress::default()).unwrap();
        let (stems, _) = finish(found, working, false).unwrap();
        sweep(&cache);
        assert!(split.is_file(), "a split in use survives a sweep");
        assert_eq!(all(&stems), audio);
        drop(stems);
        let begin = std::time::Instant::now();
        while job.exists() {
            assert!(
                begin.elapsed() < Duration::from_secs(20),
                "the job folder stayed"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
        // Cached: a checked split can be renamed into the cache while held, and its job
        // folder goes at once.
        let working = Scratch::new(&cache).unwrap();
        let job = working.dir.path().to_owned();
        let split = job.join("split.tmp");
        split_file(&split, &audio);
        let found = read_audio(&split, &Progress::default()).unwrap();
        let target = cache.join("done.s6");
        fs::rename(&split, &target).unwrap();
        let (stems, _) = finish(found, working, true).unwrap();
        assert!(!job.exists());
        assert_eq!(all(&stems), audio);
        drop(stems);
        released(&target);
    }
    #[test]
    fn a_canceled_check_stops_and_closes_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("split.s6");
        split_file(&path, &noise(3 * BLOCK));
        let p = Progress::default();
        p.cancel.store(true, Ordering::Relaxed);
        assert!(read_audio(&path, &p).is_err());
        assert!(File::options().write(true).open(&path).is_ok());
    }
}
