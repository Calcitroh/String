//! String's decoder for String for iPhone: a song read at 48 kHz stereo (f32, interleaved), gapless and resampled by
//! `string-audio`, behind a small C interface (`include/string_phone_audio.h`) the app calls from Swift. Built for
//! iOS on the build machine; tested on the PC with made-up tones.
use std::cell::RefCell;
use std::ffi::{CStr, CString, c_char};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;
use std::ptr::null_mut;
use string_audio::Stream;

/// The rate the phone plays at.
pub const RATE: u32 = 48_000;

/// An open song; Swift only holds the pointer.
pub struct SpaStream(Stream);

thread_local! {
    static LAST: RefCell<CString> = RefCell::new(CString::default());
}

fn fail(why: impl std::fmt::Display) {
    let text = CString::new(why.to_string().replace('\0', " ")).unwrap_or_default();
    LAST.with(|l| *l.borrow_mut() = text);
}

/// Runs `f`, turning a panic inside the decoder into a failure instead of taking the app down.
fn guarded<T>(fallback: T, f: impl FnOnce() -> T) -> T {
    catch_unwind(AssertUnwindSafe(f)).unwrap_or_else(|_| {
        fail("the decoder stopped on this song");
        fallback
    })
}

/// Opens the song at `path` (UTF-8). Null when it can't be played; `spa_last_error` says why.
///
/// # Safety
/// `path` is null or a NUL-terminated string.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn spa_open(path: *const c_char) -> *mut SpaStream {
    if path.is_null() {
        fail("no path");
        return null_mut();
    }
    let Ok(path) = unsafe { CStr::from_ptr(path) }.to_str() else {
        fail("the path isn't UTF-8");
        return null_mut();
    };
    guarded(null_mut(), || match Stream::open(Path::new(path), RATE) {
        Ok(s) => Box::into_raw(Box::new(SpaStream(s))),
        Err(e) => {
            fail(e);
            null_mut()
        }
    })
}

/// The song's exact length in frames at 48 kHz; 0 when the file doesn't say.
///
/// # Safety
/// `s` came from `spa_open` and isn't closed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn spa_frames(s: *const SpaStream) -> u64 {
    unsafe { s.as_ref() }.and_then(|s| s.0.frames()).unwrap_or(0)
}

/// Reads up to `frames` frames into `out` (room for `frames * 2` floats); returns how many, 0 at the end or on a
/// failure (then `spa_last_error` isn't empty).
///
/// # Safety
/// `s` came from `spa_open` and isn't closed; `out` holds `frames * 2` floats.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn spa_read(s: *mut SpaStream, out: *mut f32, frames: u32) -> u32 {
    let (Some(s), false) = (unsafe { s.as_mut() }, out.is_null()) else {
        return 0;
    };
    let out = unsafe { std::slice::from_raw_parts_mut(out, frames as usize * 2) };
    fail("");
    guarded(0, || match s.0.read(out) {
        Ok(n) => n as u32,
        Err(e) => {
            fail(e);
            0
        }
    })
}

/// Moves to `frame` (at 48 kHz); false when the song can't seek there.
///
/// # Safety
/// `s` came from `spa_open` and isn't closed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn spa_seek(s: *mut SpaStream, frame: u64) -> bool {
    let Some(s) = (unsafe { s.as_mut() }) else {
        return false;
    };
    guarded(false, || match s.0.seek(frame) {
        Ok(()) => true,
        Err(e) => {
            fail(e);
            false
        }
    })
}

/// Closes the song.
///
/// # Safety
/// `s` came from `spa_open` (or is null) and isn't used again.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn spa_close(s: *mut SpaStream) {
    if !s.is_null() {
        drop(unsafe { Box::from_raw(s) });
    }
}

/// Why the last call on this thread failed, or an empty string. Valid until the next call on this thread.
#[unsafe(no_mangle)]
pub extern "C" fn spa_last_error() -> *const c_char {
    LAST.with(|l| l.borrow().as_ptr())
}
