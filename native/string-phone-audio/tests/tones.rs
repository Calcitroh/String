//! String's decoder as the phone calls it: made-up two-second tones (ios/StringTests/Fixtures/tones) read at 48 kHz
//! stereo, whole and in pieces, from a seek, and a file that isn't sound refused.
use std::ffi::{CStr, CString};
use std::path::PathBuf;
use string_phone_audio::{SpaStream, spa_close, spa_frames, spa_last_error, spa_open, spa_read, spa_seek};

const TONES: [&str; 4] = ["tone.opus", "tone.m4a", "tone.flac", "tone.mp3"];

fn path(name: &str) -> CString {
    let p = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../ios/StringTests/Fixtures/tones").join(name);
    CString::new(p.to_str().unwrap()).unwrap()
}

fn open(name: &str) -> *mut SpaStream {
    let s = unsafe { spa_open(path(name).as_ptr()) };
    assert!(!s.is_null(), "{name}: {}", unsafe { CStr::from_ptr(spa_last_error()) }.to_string_lossy());
    s
}

fn read_all(s: *mut SpaStream, piece: u32) -> Vec<f32> {
    let mut all = Vec::new();
    let mut buf = vec![0f32; piece as usize * 2];
    loop {
        let n = unsafe { spa_read(s, buf.as_mut_ptr(), piece) } as usize;
        if n == 0 {
            return all;
        }
        all.extend_from_slice(&buf[..n * 2]);
    }
}

#[test]
fn every_tone_is_two_seconds_at_48k_and_sounds() {
    for name in TONES {
        let s = open(name);
        let frames = unsafe { spa_frames(s) };
        assert!(frames.abs_diff(96_000) <= 1, "{name}: {frames} frames");
        let all = read_all(s, 4096);
        assert_eq!(all.len() as u64, frames * 2, "{name}: read what it said");
        // FFmpeg's sine is an eighth of full scale (0.125); lossy coding brings the peak down a little (Opus: 0.09).
        let peak = all.iter().fold(0f32, |m, x| m.max(x.abs()));
        assert!(peak > 0.05, "{name} is too quiet: its loudest sample is {peak}");
        unsafe { spa_close(s) };
    }
}

#[test]
fn small_pieces_give_the_same_sound() {
    for name in TONES {
        let (a, b) = (open(name), open(name));
        assert_eq!(read_all(a, 1000), read_all(b, 65_536), "{name}");
        unsafe {
            spa_close(a);
            spa_close(b);
        }
    }
}

#[test]
fn a_seek_reads_from_there_to_the_end() {
    for name in ["tone.flac", "tone.opus"] {
        let s = open(name);
        let frames = unsafe { spa_frames(s) };
        assert!(unsafe { spa_seek(s, 48_000) }, "{name}");
        let rest = read_all(s, 4096);
        assert!((rest.len() as u64 / 2).abs_diff(frames - 48_000) <= 1, "{name}: {}", rest.len() / 2);
        unsafe { spa_close(s) };
    }
}

#[test]
fn a_file_that_isnt_sound_is_refused_with_a_reason() {
    let dir = std::env::temp_dir().join(format!("spa-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let fake = dir.join("not sound.opus");
    std::fs::write(&fake, "these are words, not sound").unwrap();
    let c = CString::new(fake.to_str().unwrap()).unwrap();
    let s = unsafe { spa_open(c.as_ptr()) };
    let _ = std::fs::remove_dir_all(&dir);
    assert!(s.is_null());
    assert!(!unsafe { CStr::from_ptr(spa_last_error()) }.to_bytes().is_empty());
}
