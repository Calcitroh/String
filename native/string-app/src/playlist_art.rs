//! A playlist's own picture, chosen from the PC. String keeps its own copy in `<data>\playlist-pictures\`: the
//! middle square of the picture, at most 1,024 px a side, so moving or deleting the original changes nothing.
//! state.json holds only the copy's file name (`pic`, see `playlist_tree`). A copy no playlist uses any more is
//! deleted only once state.json without it has been saved (`Session::pics_to_forget`, `storage.rs`), so a save that
//! fails never leaves state.json naming a deleted picture. The folder and its pictures are never used through a link.
use crate::{
    playback::Session,
    services::{self, Task},
    ui::Toast,
    view::View,
};
use egui::Context;
use image::{
    DynamicImage, GenericImageView, ImageDecoder, ImageFormat, imageops::FilterType,
    metadata::Orientation,
};
use serde_json::Value;
use std::{
    io::{Cursor, Read},
    path::{Path, PathBuf},
    sync::{
        Mutex, RwLock,
        atomic::{AtomicBool, Ordering},
    },
};
use string_core::state::ProfileFields;

pub const FOLDER: &str = "playlist-pictures";
const FILTER: &str = "Pictures|*.jpg;*.jpeg;*.png;*.webp;*.gif;*.bmp";
/// The same limits as song covers: a bigger file isn't read, a bigger picture isn't decoded.
const MAX_BYTES: u64 = 32 << 20;
const MAX_SIDE: u32 = 10_000;
/// And none that takes more than this once decoded (as for covers).
const MAX_DECODED: u64 = 400 << 20;
const SIDE: u32 = 1024;

static DIR: RwLock<Option<PathBuf>> = RwLock::new(None);
/// Tests that point the folder somewhere take turns.
#[cfg(test)]
pub static TEST_TURN: Mutex<()> = Mutex::new(());
/// Where the pictures live: called once the data folder is known.
pub fn set_root(root: &Path) {
    *DIR.write().unwrap() = Some(root.join(FOLDER));
}
pub fn dir() -> Option<PathBuf> {
    DIR.read().unwrap().clone()
}
/// A name String wrote itself: letters, digits, `-`, `_` and one extension, nothing that leads elsewhere.
fn valid(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 96
        && !name.starts_with('.')
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
        && !name.contains("..")
        // Windows drops a trailing dot: `a.jpg.` would be another name for `a.jpg`.
        && !name.ends_with('.')
}
/// Two `pic` names for one file: Windows doesn't tell `a.jpg` from `A.JPG`, and names are plain ASCII.
pub fn same(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b)
}
/// Whether a playlist in these state.json fields shows this picture.
pub fn used(fields: &ProfileFields, name: &str) -> bool {
    fields
        .get("playlists")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|p| p["pic"].as_str())
        .any(|pic| same(pic, name))
}
/// A link or junction: it could lead out of the folder, so String doesn't go through it.
fn linked(meta: &std::fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
        if meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return true;
        }
    }
    meta.file_type().is_symlink()
}
/// The folder, when it is a real folder (not yet made is fine: nothing is in it).
fn plain_dir(dir: &Path) -> bool {
    match std::fs::symlink_metadata(dir) {
        Ok(meta) => meta.is_dir() && !linked(&meta),
        Err(e) => e.kind() == std::io::ErrorKind::NotFound,
    }
}
/// The picture's file for a `pic` name: only a real file in the real folder.
pub fn path(name: &str) -> Option<PathBuf> {
    let dir = dir()?;
    if !valid(name) || !plain_dir(&dir) {
        return None;
    }
    let file = dir.join(name);
    match std::fs::symlink_metadata(&file) {
        Ok(meta) if !meta.is_file() || linked(&meta) => None,
        _ => Some(file),
    }
}

/// Read a picture, check it, square it and write String's copy into `dir`. Returns the copy's file name.
pub fn import(dir: &Path, playlist: &str, from: &Path) -> Result<String, String> {
    let unreadable = || "That picture couldn’t be read.".to_owned();
    let not_picture = |_| "That file isn’t a picture String can show.".to_owned();
    let too_big = || "That picture is over 32 MB. Pick a smaller one.".to_owned();
    let file = std::fs::File::open(from).map_err(|_| unreadable())?;
    let meta = file.metadata().map_err(|_| unreadable())?;
    if !meta.is_file() {
        return Err(unreadable());
    }
    if meta.len() > MAX_BYTES {
        return Err(too_big());
    }
    // Read from the file checked, and no more than the limit even if it grows meanwhile.
    let mut bytes = Vec::with_capacity(meta.len() as usize);
    file.take(MAX_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| unreadable())?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err(too_big());
    }
    let mut decoder = image::ImageReader::new(Cursor::new(&bytes))
        .with_guessed_format()
        .map_err(|_| unreadable())?
        .into_decoder()
        .map_err(not_picture)?;
    let (w, h) = decoder.dimensions();
    if w == 0 || h == 0 || w > MAX_SIDE || h > MAX_SIDE {
        return Err("That picture is too large. Pick one under 10,000 pixels a side.".into());
    }
    if decoder.total_bytes() > MAX_DECODED {
        return Err("That picture is too large for String to read. Pick a smaller one.".into());
    }
    // A phone photo is often stored sideways with a note to turn it: turn it, as the picker showed it.
    let turn = decoder.orientation().unwrap_or(Orientation::NoTransforms);
    let mut picture = DynamicImage::from_decoder(decoder).map_err(not_picture)?;
    picture.apply_orientation(turn);
    let square = square(&picture);
    let (name, data) = encode(playlist, &square)?;
    std::fs::create_dir_all(dir).map_err(|e| format!("The picture couldn’t be saved: {e}"))?;
    if !plain_dir(dir) {
        return Err("The picture couldn’t be saved: its folder is a link.".into());
    }
    let part = dir.join(format!("{name}.part"));
    std::fs::write(&part, data)
        .and_then(|()| std::fs::rename(&part, dir.join(&name)))
        .map_err(|e| {
            let _ = std::fs::remove_file(&part);
            format!("The picture couldn’t be saved: {e}")
        })?;
    Ok(name)
}
/// The middle square, at most `SIDE` a side.
fn square(picture: &DynamicImage) -> DynamicImage {
    let (w, h) = picture.dimensions();
    let side = w.min(h);
    let cut = picture.crop_imm((w - side) / 2, (h - side) / 2, side, side);
    if side > SIDE {
        cut.resize_exact(SIDE, SIDE, FilterType::Lanczos3)
    } else {
        cut
    }
}
/// JPEG, or PNG when the picture has see-through parts.
fn encode(playlist: &str, picture: &DynamicImage) -> Result<(String, Vec<u8>), String> {
    let clear = picture.color().has_alpha() && picture.to_rgba8().pixels().any(|p| p[3] < 255);
    let mut out = Cursor::new(vec![]);
    let ext = if clear {
        picture
            .to_rgba8()
            .write_to(&mut out, ImageFormat::Png)
            .map(|()| "png")
    } else {
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 90)
            .encode_image(&picture.to_rgb8())
            .map(|()| "jpg")
    }
    .map_err(|e| format!("The picture couldn’t be saved: {e}"))?;
    let stem: String = playlist
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-')
        .take(40)
        .collect();
    let stem = if stem.is_empty() {
        "playlist".into()
    } else {
        stem
    };
    let name = format!("{stem}-{:08x}.{ext}", rand::random::<u32>());
    Ok((name, out.into_inner()))
}
/// Delete String's copy of a picture: one no saved state.json names any more, or one just made that none ever did.
pub fn forget(name: &str) {
    if let Some(file) = path(name) {
        let _ = std::fs::remove_file(file);
    }
}

type Picked = Result<Option<String>, String>;
/// The picker that's open: the playlist it's for, the answer to come, and whether the person has since removed the
/// playlist's picture (the answer is then thrown away).
struct Pick {
    playlist: String,
    task: Task<Picked>,
    stale: bool,
}
static PICKING: Mutex<Option<Pick>> = Mutex::new(None);
/// A picture was chosen and isn't on its playlist yet: closing String waits for it (`app.rs`).
static CHOSEN: AtomicBool = AtomicBool::new(false);

pub fn picking() -> bool {
    PICKING.lock().unwrap().is_some()
}
pub fn chosen() -> bool {
    CHOSEN.load(Ordering::Acquire)
}
/// Ask for a picture for this playlist. The answer comes in through [`poll`].
pub fn choose(ctx: &Context, v: &mut View<'_>, playlist: &str) {
    if v.force_mute {
        v.views.toast.set("Pictures aren’t chosen in a self-test.");
        return;
    }
    if !services::get().pickers() {
        v.views.toast.set("Choosing a picture isn’t possible here.");
        return;
    }
    let Some(dir) = dir() else {
        return;
    };
    let mut slot = PICKING.lock().unwrap();
    if slot.is_some() {
        return;
    }
    let for_task = playlist.to_owned();
    *slot = Some(Pick {
        playlist: playlist.to_owned(),
        task: Task::run(ctx, move |s| {
            let picked = s
                .pick_files("Choose a picture for the playlist", FILTER, None, false)
                .map_err(|e| e.to_string())?;
            match picked.into_iter().next() {
                Some(file) => {
                    CHOSEN.store(true, Ordering::Release);
                    import(&dir, &for_task, &file).map(Some)
                }
                None => Ok(None),
            }
        }),
        stale: false,
    });
}
/// Take in a chosen picture. Called once a frame, minimised too, and before String closes.
pub fn poll(s: &mut Session, toast: &mut Toast) {
    let (pick, answer) = {
        let mut slot = PICKING.lock().unwrap();
        let Some(answer) = slot.as_ref().and_then(|p| p.task.poll()) else {
            return;
        };
        (slot.take().unwrap(), answer)
    };
    match answer {
        Ok(None) => {}
        Err(e) => toast.set(e),
        // Removed while it was being read: the person's last word stands.
        Ok(Some(name)) if pick.stale => forget(&name),
        Ok(Some(name)) => apply_to(s, toast, &pick.playlist, &name),
    }
    CHOSEN.store(false, Ordering::Release);
}
/// Give the playlist this picture, already in the folder.
pub fn apply(v: &mut View<'_>, playlist: &str, name: &str) {
    apply_to(v.s, &mut v.views.toast, playlist, name);
}
fn apply_to(s: &mut Session, toast: &mut Toast, playlist: &str, name: &str) {
    let Some(title) = s
        .models
        .playlists
        .iter()
        .find(|p| p.id == playlist)
        .map(|p| p.name.clone())
    else {
        // Deleted while the picker was open.
        forget(name);
        return;
    };
    s.playlist_set_pic(playlist, Some(name));
    toast.set(format!("New picture for {title}"));
}
pub fn remove(v: &mut View<'_>, playlist: &str) {
    if let Some(pick) = PICKING.lock().unwrap().as_mut()
        && pick.playlist == playlist
    {
        pick.stale = true;
    }
    v.s.playlist_set_pic(playlist, None);
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{Rgb, RgbImage, Rgba, RgbaImage};

    #[test]
    fn names_stay_inside_the_folder() {
        assert!(valid("ab12-0f3c9d2e.jpg"));
        for bad in [
            "", "..", "../x.png", "a/b.png", "a\\b.png", ".hidden", "c:x.png", "a b.png", "a.jpg.",
        ] {
            assert!(!valid(bad), "{bad}");
        }
    }

    #[test]
    fn a_wide_picture_becomes_its_middle_square_and_a_big_one_shrinks() {
        let dir = tempfile::tempdir().unwrap();
        let mut wide = RgbImage::from_pixel(3000, 1500, Rgb([10, 10, 10]));
        for y in 0..1500 {
            for x in 750..2250 {
                wide.put_pixel(x, y, Rgb([240, 240, 240]));
            }
        }
        let from = dir.path().join("wide.png");
        wide.save(&from).unwrap();
        let name = import(&dir.path().join(FOLDER), "p1", &from).unwrap();
        assert!(name.starts_with("p1-") && name.ends_with(".jpg"), "{name}");
        let saved = image::open(dir.path().join(FOLDER).join(&name)).unwrap();
        assert_eq!(saved.dimensions(), (SIDE, SIDE));
        // Only the light middle is left.
        assert!(saved.to_luma8().pixels().all(|p| p[0] > 200));
    }

    #[test]
    fn see_through_pictures_stay_png_and_small_ones_keep_their_size() {
        let dir = tempfile::tempdir().unwrap();
        let mut img = RgbaImage::from_pixel(40, 64, Rgba([200, 200, 200, 255]));
        img.put_pixel(20, 32, Rgba([0, 0, 0, 0]));
        let from = dir.path().join("clear.png");
        img.save(&from).unwrap();
        let name = import(dir.path(), "x", &from).unwrap();
        assert!(name.ends_with(".png"));
        assert_eq!(
            image::open(dir.path().join(name)).unwrap().dimensions(),
            (40, 40)
        );
    }

    #[test]
    fn one_picture_by_two_spellings_is_still_in_use() {
        let fields = serde_json::json!({"playlists": [
            {"id": "a", "pic": "Mix-0000abcd.JPG"}, {"id": "b"}, "junk"
        ]});
        let fields = fields.as_object().unwrap().clone().into();
        assert!(used(&fields, "mix-0000abcd.jpg"));
        assert!(!used(&fields, "mix-0000abce.jpg"));
    }

    /// A JPEG of this picture with an EXIF note to turn it (`orientation`, as a camera writes it).
    fn turned_jpeg(img: &RgbImage, orientation: u8) -> Vec<u8> {
        let mut plain = Cursor::new(vec![]);
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut plain, 95)
            .encode_image(img)
            .unwrap();
        let plain = plain.into_inner();
        let mut tiff = b"II*\0\x08\0\0\0\x01\0\x12\x01\x03\0\x01\0\0\0".to_vec();
        tiff.extend([orientation, 0, 0, 0, 0, 0, 0, 0]);
        let mut app1 = b"Exif\0\0".to_vec();
        app1.extend(tiff);
        let len = (app1.len() + 2) as u16;
        let mut out = plain[..2].to_vec();
        out.extend([0xff, 0xe1]);
        out.extend(len.to_be_bytes());
        out.extend(app1);
        out.extend(&plain[2..]);
        out
    }

    #[test]
    fn a_photo_stored_sideways_is_turned_as_the_picker_shows_it() {
        let dir = tempfile::tempdir().unwrap();
        // Dark on the left, light on the right, with a note to turn it a quarter clockwise: the dark half on top.
        let mut img = RgbImage::from_pixel(40, 20, Rgb([235, 235, 235]));
        for y in 0..20 {
            for x in 0..20 {
                img.put_pixel(x, y, Rgb([20, 20, 20]));
            }
        }
        let from = dir.path().join("phone.jpg");
        std::fs::write(&from, turned_jpeg(&img, 6)).unwrap();
        let name = import(dir.path(), "p", &from).unwrap();
        let saved = image::open(dir.path().join(name)).unwrap().to_luma8();
        assert_eq!(saved.dimensions(), (20, 20));
        assert!(saved.get_pixel(10, 3)[0] < 80, "the top is the dark half");
        assert!(saved.get_pixel(10, 16)[0] > 180, "the bottom is the light half");
    }

    #[test]
    fn a_linked_folder_is_never_used() {
        let _turn = TEST_TURN.lock().unwrap_or_else(|e| e.into_inner());
        let root = tempfile::tempdir().unwrap();
        let elsewhere = root.path().join("elsewhere");
        std::fs::create_dir(&elsewhere).unwrap();
        std::fs::write(elsewhere.join("p-00000001.jpg"), b"someone else's").unwrap();
        let junction = root.path().join(FOLDER);
        let made = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(&junction)
            .arg(&elsewhere)
            .output()
            .is_ok_and(|o| o.status.success());
        if !made {
            return; // No junctions here (not Windows): nothing to check.
        }
        set_root(root.path());
        assert!(path("p-00000001.jpg").is_none());
        forget("p-00000001.jpg");
        assert!(elsewhere.join("p-00000001.jpg").exists());
        let from = root.path().join("pick.png");
        RgbImage::from_pixel(8, 8, Rgb([90, 90, 90]))
            .save(&from)
            .unwrap();
        assert!(import(&junction, "p", &from).is_err());
        assert_eq!(std::fs::read_dir(&elsewhere).unwrap().count(), 1);
        std::fs::remove_dir(&junction).unwrap();
    }

    /// A PNG chunk: length, type, data, CRC.
    fn chunk(kind: &[u8; 4], data: &[u8]) -> Vec<u8> {
        let mut crc = !0u32;
        for &b in kind.iter().chain(data) {
            crc ^= u32::from(b);
            for _ in 0..8 {
                crc = if crc & 1 == 1 { (crc >> 1) ^ 0xedb8_8320 } else { crc >> 1 };
            }
        }
        let mut out = (data.len() as u32).to_be_bytes().to_vec();
        out.extend(kind);
        out.extend(data);
        out.extend((!crc).to_be_bytes());
        out
    }

    #[test]
    fn a_picture_too_big_to_decode_is_refused_before_decoding() {
        let dir = tempfile::tempdir().unwrap();
        // 10,000 px a side is allowed, but with 16-bit RGBA it would take 763 MiB to decode.
        let mut ihdr = 10_000u32.to_be_bytes().to_vec();
        ihdr.extend(10_000u32.to_be_bytes());
        ihdr.extend([16, 6, 0, 0, 0]);
        let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
        png.extend(chunk(b"IHDR", &ihdr));
        png.extend(chunk(b"IDAT", &[0x78, 0x9c, 0x03, 0, 0, 0, 0, 1]));
        png.extend(chunk(b"IEND", &[]));
        let from = dir.path().join("huge.png");
        std::fs::write(&from, png).unwrap();
        let err = import(&dir.path().join(FOLDER), "x", &from).unwrap_err();
        assert!(err.contains("too large"), "{err}");
        assert!(!dir.path().join(FOLDER).exists());
    }

    #[test]
    fn files_that_are_not_pictures_are_refused() {
        let dir = tempfile::tempdir().unwrap();
        let from = dir.path().join("notes.png");
        std::fs::write(&from, b"not a picture at all").unwrap();
        assert!(import(dir.path(), "x", &from).is_err());
        assert!(import(dir.path(), "x", &dir.path().join("missing.png")).is_err());
        assert!(import(dir.path(), "x", dir.path()).is_err());
        let left: Vec<_> = std::fs::read_dir(dir.path()).unwrap().collect();
        assert_eq!(left.len(), 1, "nothing written");
    }
}
