use super::{Controls, Loaded};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::{BufWriter, Read, Write},
    os::windows::{
        fs::{MetadataExt, OpenOptionsExt},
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
use string_audio::stems::{Audio, Binding, Mix, Processor, RATE};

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

#[cfg(test)]
fn read(path: &Path) -> Result<Arc<Audio>> {
    read_audio(path, &Progress::default())
}
fn read_audio(path: &Path, progress: &Progress) -> Result<Arc<Audio>> {
    let mut f = File::open(path)?;
    let n = f.metadata()?.len();
    if n <= 40 || (n - 40) % FRAME != 0 || (n - 40) / FRAME > 12 * 60 * RATE as u64 {
        return Err("Incomplete separation".into());
    }
    let mut header = [0; 8];
    f.read_exact(&mut header)?;
    if &header != b"STR6PCM1" {
        return Err("Unknown separation format".into());
    }
    let mut frames = vec![[0i16; 12]; ((n - 40) / FRAME) as usize];
    let bytes = bytemuck::cast_slice_mut(&mut frames);
    let mut digest = Sha256::new();
    for chunk in bytes.chunks_mut(1024 * 1024) {
        if progress.cancel.load(Ordering::Relaxed) {
            return Err("Separation canceled".into());
        }
        f.read_exact(chunk)?;
        digest.update(&*chunk);
    }
    let mut checksum = [0u8; 32];
    f.read_exact(&mut checksum)?;
    if digest.finalize()[..] != checksum {
        return Err("Cached audio is damaged".into());
    }
    Ok(Arc::new(frames))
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
    let loaded = |frames: Arc<Audio>, cached| {
        Some(Loaded {
            frames,
            settings: settings.clone(),
            cached,
            controls: controls.clone(),
        })
    };
    if let Ok(frames) = read_audio(&target, progress) {
        if cancelled() {
            return Ok(None);
        }
        if key(source)? != fingerprint {
            return Err("Song changed while loading its split.".into());
        }
        return Ok(loaded(frames, true));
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
    let frames = read_audio(&split, progress)?;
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
    Ok(loaded(frames, cached))
}

pub fn export(
    folder: &Path,
    name: &str,
    frames: Arc<Audio>,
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
        frames,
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
            for i in 0..n {
                for v in dsp.export_frame(i) {
                    sample(v)?;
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
        let energy: [i64; 6] = std::array::from_fn(|n| {
            l.frames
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
        assert_eq!(l.frames, again.frames);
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
            Arc::new(vec![frame; 44100]),
            Mix::default(),
            None,
        )
        .unwrap();
        let settings = dir.path().join(format!("{}.json", key(&original).unwrap()));
        let frames = Arc::new(vec![[0i16; 12]; 44100]);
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
        let path = export(dir.path(), "a/b:?", Arc::new(vec![frame; 44100]), mix, None).unwrap();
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
}
