//! Backup copies stay inside the profile's own folders. A profile opened with `--data` keeps its backups inside it, and
//! a folder someone else can write to could hold links: a file link that would copy another file into the backups, or
//! a folder link that would send the copies, and the cleanup of old ones, somewhere else. Folders are resolved once,
//! and each file is read through one handle whose final path must lie directly in the folder it was asked for, with no
//! other name (a hard link). The folders String was given may themselves be links: the person chose them.
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read},
    path::{Path, PathBuf},
};

fn same(a: &Path, b: &Path) -> bool {
    a.as_os_str().to_string_lossy().to_lowercase() == b.as_os_str().to_string_lossy().to_lowercase()
}

fn outside(path: &Path) -> io::Error {
    io::Error::new(
        io::ErrorKind::PermissionDenied,
        format!(
            "{} leads outside String's folder (a link), so it isn't used",
            path.display()
        ),
    )
}

/// A folder as Windows resolves it, created if missing.
pub(super) fn resolve(dir: &Path) -> io::Result<PathBuf> {
    fs::create_dir_all(dir)?;
    fs::canonicalize(dir)
}

/// `parent\name` (created if missing) as a real folder directly inside the resolved `parent`, never a link elsewhere.
pub(super) fn subfolder(parent: &Path, name: impl AsRef<Path>) -> io::Result<PathBuf> {
    let want = parent.join(name);
    let got = resolve(&want)?;
    if !same(&got, &want) {
        return Err(outside(&want));
    }
    Ok(got)
}

/// The backup folder resolved; when it's configured inside the data folder (as with `--data`), it must resolve to that
/// same place inside the resolved data folder.
pub(super) fn backup_folder(root: &Path, backup: &Path) -> io::Result<PathBuf> {
    match backup.strip_prefix(root) {
        Ok(rel) if !rel.as_os_str().is_empty() => subfolder(&resolve(root)?, rel),
        _ => resolve(backup),
    }
}

/// The bytes of `dir\name` (`dir` resolved), or `None` when there is no such file.
pub(super) fn read_inside(dir: &Path, name: impl AsRef<Path>) -> io::Result<Option<Vec<u8>>> {
    let path = dir.join(name);
    let mut file = match open(&path) {
        Ok(f) => f,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    let (at, links) = identity(&file)?;
    if !file.metadata()?.is_file() || links != 1 || !at.parent().is_some_and(|p| same(p, dir)) {
        return Err(outside(&path));
    }
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)?;
    Ok(Some(bytes))
}

#[cfg(windows)]
fn open(path: &Path) -> io::Result<File> {
    use std::os::windows::fs::OpenOptionsExt;
    // Others may read it, or rename and replace it (String's own saves do), but not write into it while it's read.
    OpenOptions::new()
        .read(true)
        .share_mode(0x1 | 0x4)
        .open(path)
}
#[cfg(not(windows))]
fn open(path: &Path) -> io::Result<File> {
    OpenOptions::new().read(true).open(path)
}

/// Where the open file really is, and how many names it has.
#[cfg(windows)]
fn identity(file: &File) -> io::Result<(PathBuf, u32)> {
    use std::{ffi::OsString, os::windows::ffi::OsStringExt, os::windows::io::AsRawHandle};
    #[repr(C)]
    #[derive(Default)]
    struct Info {
        attributes: u32,
        times: [u32; 6],
        volume: u32,
        size: [u32; 2],
        links: u32,
        index: [u32; 2],
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetFinalPathNameByHandleW(
            handle: *mut std::ffi::c_void,
            path: *mut u16,
            size: u32,
            flags: u32,
        ) -> u32;
        fn GetFileInformationByHandle(handle: *mut std::ffi::c_void, info: *mut Info) -> i32;
    }
    let mut info = Info::default();
    if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let mut name = vec![0u16; 32768];
    let n = unsafe {
        GetFinalPathNameByHandleW(
            file.as_raw_handle(),
            name.as_mut_ptr(),
            name.len() as u32,
            0,
        )
    };
    if n == 0 || n as usize >= name.len() {
        return Err(io::Error::last_os_error());
    }
    Ok((OsString::from_wide(&name[..n as usize]).into(), info.links))
}
#[cfg(not(windows))]
fn identity(file: &File) -> io::Result<(PathBuf, u32)> {
    let _ = file;
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "guarded reads need Windows",
    ))
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use std::process::Command;

    fn junction(link: &Path, target: &Path) {
        let ok = Command::new("cmd")
            .args(["/d", "/c", "mklink", "/J"])
            .arg(link)
            .arg(target)
            .output()
            .unwrap()
            .status
            .success();
        assert!(ok, "could not make a junction for the test");
    }

    #[test]
    fn reads_plain_files_and_refuses_ones_that_lead_elsewhere() {
        let dir = tempfile::tempdir().unwrap();
        let private = tempfile::tempdir().unwrap();
        fs::write(private.path().join("secret.json"), b"private").unwrap();
        let profile = resolve(&dir.path().join("profile")).unwrap();
        fs::write(profile.join("state.json"), b"{}").unwrap();
        assert_eq!(
            read_inside(&profile, "state.json").unwrap().as_deref(),
            Some(&b"{}"[..])
        );
        assert_eq!(read_inside(&profile, "missing.json").unwrap(), None);
        // a hard link to a file outside has the same bytes, but a second name
        fs::hard_link(
            private.path().join("secret.json"),
            profile.join("listening.json"),
        )
        .unwrap();
        assert!(read_inside(&profile, "listening.json").is_err());
        // a folder link inside the profile: a file read through it isn't directly in the profile
        junction(&profile.join("linked"), private.path());
        assert!(read_inside(&profile, Path::new("linked").join("secret.json")).is_err());
        assert!(subfolder(&profile, "linked").is_err());
        // configured inside the data folder, a backup folder that is a link is refused
        let root = dir.path().join("profile");
        assert!(backup_folder(&root, &root.join("linked")).is_err());
        let real = backup_folder(&root, &root.join("backup")).unwrap();
        assert!(same(&real, &profile.join("backup")));
        // configured elsewhere (Documents), it's the person's choice
        assert!(same(
            &backup_folder(&root, private.path()).unwrap(),
            &fs::canonicalize(private.path()).unwrap()
        ));
        fs::remove_dir(profile.join("linked")).unwrap();
    }
}
