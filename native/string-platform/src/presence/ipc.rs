//! Discord's local pipe (`\\.\pipe\discord-ipc-N`): frames of an opcode and a length (little-endian u32s), then JSON.
//! Reads never block (PeekNamedPipe says what has arrived), so one thread both listens and writes: a blocking read on a
//! pipe opened this way would hold up every write until something came in.

use serde_json::Value;
use std::fs::{File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::AsRawHandle;
use windows::Win32::Foundation::{ERROR_PIPE_BUSY, HANDLE};
use windows::Win32::Storage::FileSystem::SECURITY_IDENTIFICATION;
use windows::Win32::System::Pipes::{PeekNamedPipe, WaitNamedPipeW};
use windows::core::HSTRING;

pub(crate) const HANDSHAKE: u32 = 0;
pub(crate) const FRAME: u32 = 1;
pub(crate) const CLOSE: u32 = 2;
pub(crate) const PING: u32 = 3;
pub(crate) const PONG: u32 = 4;

/// Frames longer than this are nonsense: the connection is dropped.
const LONGEST: usize = 1 << 20;

pub(crate) struct Frame {
    pub op: u32,
    pub raw: String,
    pub json: Value,
}

pub(crate) struct Pipe {
    file: File,
    buf: Vec<u8>,
}

/// Pipe names are shared by everyone signed in to the PC: a pipe made by another person's Discord, or by anything
/// else that isn't running as this person in this Windows session (a service, a program started as another account),
/// never hears what this person plays. A process String may not even look at counts as someone else's.
fn same_session(file: &File) -> bool {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetNamedPipeServerProcessId(pipe: *mut std::ffi::c_void, pid: *mut u32) -> i32;
        fn ProcessIdToSessionId(pid: u32, session: *mut u32) -> i32;
    }
    let (mut server, mut theirs, mut ours) = (0u32, 0u32, 0u32);
    let session = unsafe {
        GetNamedPipeServerProcessId(file.as_raw_handle(), &mut server) != 0
            && ProcessIdToSessionId(server, &mut theirs) != 0
            && ProcessIdToSessionId(std::process::id(), &mut ours) != 0
            && theirs == ours
    };
    session && same_user(server)
}

/// The account a process runs as is this process's own.
fn same_user(pid: u32) -> bool {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::Security::{EqualSid, GetTokenInformation, TOKEN_QUERY, TOKEN_USER, TokenUser};
    use windows::Win32::System::Threading::{
        GetCurrentProcess, OpenProcess, OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION,
    };
    // the TOKEN_USER of a process, in a buffer aligned for it
    fn user(process: HANDLE) -> Option<Vec<u64>> {
        unsafe {
            let mut token = HANDLE::default();
            OpenProcessToken(process, TOKEN_QUERY, &mut token).ok()?;
            let mut len = 0u32;
            let _ = GetTokenInformation(token, TokenUser, None, 0, &mut len);
            let mut buf = vec![0u64; (len as usize).div_ceil(8).max(1)];
            let ok = len > 0
                && GetTokenInformation(token, TokenUser, Some(buf.as_mut_ptr().cast()), len, &mut len)
                    .is_ok();
            let _ = CloseHandle(token);
            ok.then_some(buf)
        }
    }
    unsafe {
        let Ok(process) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
            return false;
        };
        let theirs = user(process);
        let _ = CloseHandle(process);
        let (Some(theirs), Some(ours)) = (theirs, user(GetCurrentProcess())) else {
            return false;
        };
        let (a, b) = (&*theirs.as_ptr().cast::<TOKEN_USER>(), &*ours.as_ptr().cast::<TOKEN_USER>());
        EqualSid(a.User.Sid, b.User.Sid).is_ok()
    }
}

impl Pipe {
    /// The first of `names` that answers (a busy one is given 0.4 s); `None` if none does.
    pub fn connect(names: &[String]) -> Option<Pipe> {
        for name in names {
            let path = format!(r"\\.\pipe\{name}");
            for attempt in 0..2 {
                // whoever made the pipe may learn who String runs as, never act as them
                let open = OpenOptions::new()
                    .read(true)
                    .write(true)
                    .security_qos_flags(SECURITY_IDENTIFICATION.0)
                    .open(&path);
                match open {
                    Ok(file) if !same_session(&file) => break,
                    Ok(file) => {
                        return Some(Pipe {
                            file,
                            buf: Vec::new(),
                        });
                    }
                    Err(e)
                        if attempt == 0 && e.raw_os_error() == Some(ERROR_PIPE_BUSY.0 as i32) =>
                    unsafe {
                        let _ = WaitNamedPipeW(&HSTRING::from(path.as_str()), 400);
                    },
                    Err(_) => break,
                }
            }
        }
        None
    }

    pub fn send(&mut self, op: u32, json: &str) -> io::Result<()> {
        let mut frame = Vec::with_capacity(8 + json.len());
        frame.extend_from_slice(&op.to_le_bytes());
        frame.extend_from_slice(&(json.len() as u32).to_le_bytes());
        frame.extend_from_slice(json.as_bytes());
        self.file.write_all(&frame)?;
        self.file.flush()
    }

    /// The whole frames that have arrived (none is fine); an error once Discord has gone or sends nonsense. At most about
    /// a frame's worth is read at a time, so a pipe that never stops sending can't hold it up.
    pub fn poll(&mut self) -> io::Result<Vec<Frame>> {
        while self.buf.len() < 8 + LONGEST {
            let mut waiting = 0u32;
            let handle = HANDLE(self.file.as_raw_handle());
            unsafe { PeekNamedPipe(handle, None, 0, None, Some(&mut waiting), None) }?;
            if waiting == 0 {
                break;
            }
            let mut chunk = vec![0u8; waiting.min(64 * 1024) as usize];
            let n = self.file.read(&mut chunk)?;
            if n == 0 {
                return Err(io::ErrorKind::UnexpectedEof.into());
            }
            self.buf.extend_from_slice(&chunk[..n]);
        }
        let mut frames = Vec::new();
        while self.buf.len() >= 8 {
            let op = u32::from_le_bytes(self.buf[0..4].try_into().unwrap());
            let len = u32::from_le_bytes(self.buf[4..8].try_into().unwrap()) as usize;
            if len > LONGEST {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "frame too large",
                ));
            }
            if self.buf.len() < 8 + len {
                break;
            }
            let raw = String::from_utf8_lossy(&self.buf[8..8 + len]).into_owned();
            self.buf.drain(..8 + len);
            let json = serde_json::from_str(&raw).unwrap_or(Value::Null);
            frames.push(Frame { op, raw, json });
        }
        Ok(frames)
    }
}

#[cfg(test)]
mod tests {
    // Pipes of the tests' own, never Discord's.
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::mpsc;
    use std::thread;
    use std::time::{Duration, Instant};
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::Security::{
        GetTokenInformation, RevertToSelf, SECURITY_IMPERSONATION_LEVEL, SecurityIdentification,
        TOKEN_QUERY, TokenImpersonationLevel,
    };
    use windows::Win32::Storage::FileSystem::{PIPE_ACCESS_DUPLEX, ReadFile, WriteFile};
    use windows::Win32::System::Pipes::{
        ConnectNamedPipe, CreateNamedPipeW, ImpersonateNamedPipeClient, PIPE_READMODE_BYTE,
        PIPE_TYPE_BYTE, PIPE_WAIT,
    };
    use windows::Win32::System::Threading::{GetCurrentThread, OpenThreadToken};

    fn name() -> String {
        static N: AtomicUsize = AtomicUsize::new(0);
        let n = N.fetch_add(1, Ordering::Relaxed);
        format!("string-platform-ipc-test-{}-{n}", std::process::id())
    }

    /// The server's end of a new pipe, as a number so it can go to another thread.
    fn server(name: &str) -> isize {
        let h = unsafe {
            CreateNamedPipeW(
                &HSTRING::from(format!(r"\\.\pipe\{name}")),
                PIPE_ACCESS_DUPLEX,
                PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT,
                1,
                1 << 22,
                65536,
                0,
                None,
            )
        };
        assert!(!h.is_invalid(), "the test's pipe");
        h.0 as isize
    }

    fn waiting(pipe: &Pipe) -> u32 {
        let mut n = 0u32;
        let handle = HANDLE(pipe.file.as_raw_handle());
        unsafe { PeekNamedPipe(handle, None, 0, None, Some(&mut n), None) }.unwrap();
        n
    }

    #[test]
    fn this_users_own_process_is_this_user() {
        assert!(same_user(std::process::id()));
        // the System process: another account, which String may not look into
        assert!(!same_user(4));
        assert!(!same_user(0));
    }

    #[test]
    fn whoever_made_the_pipe_cannot_act_as_string() {
        let name = name();
        let h = server(&name);
        let level = thread::spawn(move || unsafe {
            let h = HANDLE(h as _);
            let _ = ConnectNamedPipe(h, None);
            let mut b = [0u8; 64];
            let mut n = 0u32;
            ReadFile(h, Some(&mut b), Some(&mut n), None).unwrap();
            ImpersonateNamedPipeClient(h).unwrap();
            let mut token = HANDLE::default();
            OpenThreadToken(GetCurrentThread(), TOKEN_QUERY, true, &mut token).unwrap();
            let mut level = SECURITY_IMPERSONATION_LEVEL::default();
            let mut len = 0u32;
            GetTokenInformation(
                token,
                TokenImpersonationLevel,
                Some(&mut level as *mut _ as *mut _),
                size_of::<SECURITY_IMPERSONATION_LEVEL>() as u32,
                &mut len,
            )
            .unwrap();
            RevertToSelf().unwrap();
            let _ = CloseHandle(token);
            let _ = CloseHandle(h);
            level
        });
        let mut pipe = Pipe::connect(&[name]).expect("the test's pipe");
        pipe.send(HANDSHAKE, "{}").unwrap();
        let level = level.join().unwrap();
        assert!(
            level.0 <= SecurityIdentification.0,
            "the pipe's maker could act as String: {level:?}"
        );
    }

    #[test]
    fn a_flood_is_taken_about_a_frame_at_a_time() {
        // more waiting at once than a frame can be: one poll reads about a frame's worth and leaves the rest
        let name = name();
        let h = server(&name);
        let body = format!(r#"{{"p":"{}"}}"#, "x".repeat(64 * 1024));
        let mut flood = Vec::new();
        for _ in 0..48 {
            flood.extend_from_slice(&PING.to_le_bytes());
            flood.extend_from_slice(&(body.len() as u32).to_le_bytes());
            flood.extend_from_slice(body.as_bytes());
        }
        let total = flood.len();
        let (stop, stopped) = mpsc::channel::<()>();
        let writer = thread::spawn(move || unsafe {
            let h = HANDLE(h as _);
            let _ = ConnectNamedPipe(h, None);
            let mut n = 0u32;
            let _ = WriteFile(h, Some(&flood), Some(&mut n), None);
            let _ = stopped.recv();
            let _ = CloseHandle(h);
        });
        let mut pipe = Pipe::connect(&[name]).expect("the test's pipe");
        let end = Instant::now() + Duration::from_secs(10);
        while (waiting(&pipe) as usize) < total {
            assert!(Instant::now() < end, "the flood never arrived");
            thread::sleep(Duration::from_millis(10));
        }
        let first = pipe.poll().unwrap();
        let taken = first.len() * (8 + body.len()) + pipe.buf.len();
        assert!(!first.is_empty());
        assert!(
            taken <= 8 + LONGEST + 64 * 1024,
            "{taken} bytes in one poll"
        );
        assert!(waiting(&pipe) > 0, "the rest waits for the next poll");
        let mut got = first.len();
        while got < 48 {
            assert!(Instant::now() < end, "{got} of 48 frames");
            got += pipe.poll().unwrap().len();
        }
        assert_eq!(got, 48);
        drop(stop);
        writer.join().unwrap();
    }
}
