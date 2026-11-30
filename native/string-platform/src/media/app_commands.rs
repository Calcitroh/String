//! Transport keys delivered directly to the focused HWND, including older keyboards and remotes.
use super::MediaButton;
use crate::{Hwnd, no_unwind};
use std::io;
use windows::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, WPARAM},
    UI::{
        Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
        WindowsAndMessaging::{FAPPCOMMAND_MASK, WM_APPCOMMAND, WM_NCDESTROY},
    },
};

pub struct AppCommands {
    hwnd: HWND,
    _callback: Box<Callback>,
}

struct Callback(Box<dyn Fn(MediaButton)>);
const SUBCLASS: usize = 0x5354_524d;

impl AppCommands {
    /// Attach and drop on the window's thread. The callback queues work for the player.
    pub fn new(hwnd: Hwnd, post: impl Fn(MediaButton) + 'static) -> io::Result<Self> {
        let callback = Box::new(Callback(Box::new(post)));
        let data = &*callback as *const Callback as usize;
        if !unsafe { SetWindowSubclass(hwnd.get(), Some(receive), SUBCLASS, data) }.as_bool() {
            return Err(io::Error::last_os_error());
        }
        Ok(Self {
            hwnd: hwnd.get(),
            _callback: callback,
        })
    }
}

impl Drop for AppCommands {
    fn drop(&mut self) {
        unsafe {
            let _ = RemoveWindowSubclass(self.hwnd, Some(receive), SUBCLASS);
        }
    }
}

unsafe extern "system" fn receive(
    hwnd: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
    id: usize,
    data: usize,
) -> LRESULT {
    if msg == WM_NCDESTROY {
        // the window's last message: nothing comes here after it
        unsafe {
            let _ = RemoveWindowSubclass(hwnd, Some(receive), id);
        }
    } else if msg == WM_APPCOMMAND {
        // GET_APPCOMMAND_LPARAM strips the high-word device flags (key, mouse or OEM).
        let command = ((lp.0 as u32 >> 16) & !FAPPCOMMAND_MASK) as u16;
        let button = match command {
            11 => Some(MediaButton::Next),
            12 => Some(MediaButton::Previous),
            13 => Some(MediaButton::Stop),
            14 => Some(MediaButton::Toggle),
            46 => Some(MediaButton::Play),
            47 => Some(MediaButton::Pause),
            49 => Some(MediaButton::FastForward),
            50 => Some(MediaButton::Rewind),
            _ => None,
        };
        if let Some(b) = button {
            let callback = unsafe { &*(data as *const Callback) };
            no_unwind(|| (callback.0)(b));
            // TRUE consumes it. Forwarding it as well can dispatch the same key twice.
            return LRESULT(1);
        }
    }
    unsafe { DefSubclassProc(hwnd, msg, wp, lp) }
}

#[cfg(test)]
mod tests {
    // On a hidden window of the tests' own.
    use super::*;
    use crate::test_window::TestWindow;
    use std::cell::RefCell;
    use std::rc::Rc;
    use windows::Win32::UI::WindowsAndMessaging::SendMessageW;

    fn key(w: &TestWindow, command: u32) -> LRESULT {
        unsafe {
            SendMessageW(
                w.hwnd.get(),
                WM_APPCOMMAND,
                Some(WPARAM(w.hwnd.0 as usize)),
                Some(LPARAM((command << 16) as isize)),
            )
        }
    }

    #[test]
    fn keys_reach_the_callback_until_dropped() {
        let w = TestWindow::new();
        let got = Rc::new(RefCell::new(Vec::new()));
        let seen = got.clone();
        let keys = AppCommands::new(w.hwnd, move |b| seen.borrow_mut().push(b)).unwrap();
        assert_eq!(key(&w, 14), LRESULT(1));
        key(&w, 11);
        key(&w, 8); // volume mute: not String's
        assert_eq!(*got.borrow(), [MediaButton::Toggle, MediaButton::Next]);
        drop(keys);
        key(&w, 12);
        assert_eq!(got.borrow().len(), 2, "unhooked when dropped");
    }

    #[test]
    fn a_panicking_callback_does_not_end_the_program() {
        // a panic unwinding into Windows would end the process; it stays in the callback instead
        let w = TestWindow::new();
        let calls = Rc::new(std::cell::Cell::new(0));
        let seen = calls.clone();
        let _keys = AppCommands::new(w.hwnd, move |_| {
            seen.set(seen.get() + 1);
            panic!("the test's own panic");
        })
        .unwrap();
        assert_eq!(key(&w, 14), LRESULT(1), "still taken");
        key(&w, 14);
        assert_eq!(calls.get(), 2);
    }

    #[test]
    fn only_the_window_s_own_thread_can_hook_it() {
        // so dropping, on the same thread, always unhooks a window that still exists
        let w = TestWindow::new();
        let hwnd = w.hwnd;
        let refused = std::thread::spawn(move || AppCommands::new(hwnd, |_| {}).is_err())
            .join()
            .unwrap();
        assert!(refused);
    }

    #[test]
    fn the_window_can_go_first() {
        let w = TestWindow::new();
        let keys = AppCommands::new(w.hwnd, |_| {}).unwrap();
        drop(w);
        drop(keys);
    }
}
