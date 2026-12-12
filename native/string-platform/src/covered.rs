//! Whether anything String draws can be seen: other windows may hide all of it.
//!
//! Windows says when a window is minimised, but never when other windows cover it, and winit has no `Occluded` event
//! there: a covered window that asks for frames gets one every screen refresh, all of them unseen. [`hidden`] works
//! it out the way Chromium's occlusion tracker does: the client area (what String draws; Windows draws the title
//! bar) less every window above it that surely hides what's behind it.
//!
//! It errs towards "showing". A window counts as a cover only when it's visible, not minimised, not cloaked, not
//! click-through, not a tool window (they float and can be bigger than they look; the taskbar is one, but it is
//! what it looks like, so it counts), not see-through (layered with alpha or a colour key, or drawn with
//! `UpdateLayeredWindow`, whose transparency can't be asked) and has no shape of its own but one rectangle (the
//! taskbar's is one; a window is clipped to it). Its edges are its visible
//! frame (DWM's extended frame bounds), not the wider rectangle that holds its invisible resize borders and shadow.
//! Anything that can't be read counts as no cover. What lies off every screen can't be seen either: a window that
//! reaches under the taskbar and past the bottom of the screen is hidden once the rest of it is.

use crate::Hwnd;
use windows::Win32::Foundation::{HWND, LPARAM, POINT, RECT};
use windows::Win32::Graphics::Dwm::{
    DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS, DWMWINDOWATTRIBUTE, DwmGetWindowAttribute,
};
use windows::Win32::Graphics::Gdi::{
    ClientToScreen, EnumDisplayMonitors, GetWindowRgnBox, HDC, HMONITOR, RGN_ERROR, SIMPLEREGION,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GW_HWNDPREV, GWL_EXSTYLE, GetClassNameW, GetClientRect, GetLayeredWindowAttributes, GetWindow,
    GetWindowRect,
    GetWindowLongPtrW, IsIconic, IsWindowVisible, LAYERED_WINDOW_ATTRIBUTES_FLAGS, LWA_ALPHA,
    LWA_COLORKEY, WS_EX_LAYERED, WS_EX_TOOLWINDOW, WS_EX_TRANSPARENT,
};
use windows::core::BOOL;

/// The taskbar's window classes (the main screen's and the others'): tool windows that cover what they look like.
const TASKBARS: [&str; 2] = ["Shell_TrayWnd", "Shell_SecondaryTrayWnd"];

/// The most windows above it that are looked at: a z-order changing under the walk can't keep it going.
const MAX_WINDOWS: usize = 4096;
/// The most pieces of the client area left showing that are followed: past it, it counts as showing.
const MAX_PIECES: usize = 512;

/// A rectangle on screen in physical pixels; `right` and `bottom` are just outside it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Bounds {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl Bounds {
    pub fn new(left: i32, top: i32, right: i32, bottom: i32) -> Bounds {
        Bounds {
            left,
            top,
            right,
            bottom,
        }
    }

    fn is_empty(self) -> bool {
        self.right <= self.left || self.bottom <= self.top
    }

    /// The part of `self` inside `other`, if any.
    fn within(self, other: Bounds) -> Option<Bounds> {
        let b = Bounds::new(
            self.left.max(other.left),
            self.top.max(other.top),
            self.right.min(other.right),
            self.bottom.min(other.bottom),
        );
        (!b.is_empty()).then_some(b)
    }

    /// The parts of `self` outside `cover`, added to `out`: none, itself, or up to four strips.
    fn subtract(self, cover: Bounds, out: &mut Vec<Bounds>) {
        let top = self.top.max(cover.top);
        let bottom = self.bottom.min(cover.bottom);
        let left = self.left.max(cover.left);
        let right = self.right.min(cover.right);
        if right <= left || bottom <= top {
            out.push(self);
            return;
        }
        let strips = [
            Bounds::new(self.left, self.top, self.right, top),
            Bounds::new(self.left, bottom, self.right, self.bottom),
            Bounds::new(self.left, top, left, bottom),
            Bounds::new(right, top, self.right, bottom),
        ];
        out.extend(strips.into_iter().filter(|s| !s.is_empty()));
    }
}

impl From<RECT> for Bounds {
    fn from(r: RECT) -> Bounds {
        Bounds::new(r.left, r.top, r.right, r.bottom)
    }
}

/// Whether `covers` together hide every pixel of `area` that lies on one of the `screens`. An empty area isn't hidden
/// (there's nothing to judge), one off every screen is, and one broken into more pieces than can be followed counts
/// as showing. No screens (they couldn't be read) means the whole area counts.
pub fn hidden_by(
    area: Bounds,
    screens: &[Bounds],
    covers: impl IntoIterator<Item = Bounds>,
) -> bool {
    if area.is_empty() {
        return false;
    }
    let mut showing: Vec<Bounds> = if screens.is_empty() {
        vec![area]
    } else {
        screens.iter().filter_map(|&s| area.within(s)).collect()
    };
    if showing.is_empty() {
        return true;
    }
    let mut next = Vec::new();
    for cover in covers {
        if cover.is_empty() {
            continue;
        }
        next.clear();
        for piece in &showing {
            piece.subtract(cover, &mut next);
        }
        if next.is_empty() {
            return true;
        }
        if next.len() > MAX_PIECES {
            return false;
        }
        std::mem::swap(&mut showing, &mut next);
    }
    false
}

/// What a window above String may do to it. The parts a [`Window`] holds are read from Windows by [`window`].
#[derive(Clone, Copy, Debug, Default)]
pub struct Window {
    pub visible: bool,
    pub minimized: bool,
    pub cloaked: bool,
    pub click_through: bool,
    pub tool: bool,
    /// For a layered window: its constant alpha and colour key, or `None` when it draws per-pixel alpha
    /// (`UpdateLayeredWindow`), which can't be asked.
    pub layered: Option<Option<Layered>>,
    /// A shape of its own (`SetWindowRgn`).
    pub shape: Shape,
    /// Its visible frame, if Windows gave it.
    pub frame: Option<Bounds>,
}

/// A window's own shape (`SetWindowRgn`), as far as it matters here.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Shape {
    /// None: the window is its frame.
    #[default]
    None,
    /// One rectangle, on screen (the taskbar has one): the window shows only there.
    Rect(Bounds),
    /// Empty, or more than one rectangle: it can't be trusted to hide anything.
    Other,
}

#[derive(Clone, Copy, Debug)]
pub struct Layered {
    pub alpha: Option<u8>,
    pub color_key: bool,
}

impl Window {
    /// The part of the screen this window surely hides, if any.
    pub fn cover(&self) -> Option<Bounds> {
        if !self.visible || self.minimized || self.cloaked || self.click_through || self.tool {
            return None;
        }
        match self.layered {
            Some(None) => return None,
            Some(Some(l)) if l.color_key || l.alpha.is_some_and(|a| a < 255) => return None,
            _ => {}
        }
        let frame = self.frame.filter(|f| !f.is_empty())?;
        match self.shape {
            Shape::None => Some(frame),
            Shape::Rect(r) => frame.within(r),
            Shape::Other => None,
        }
    }
}

/// Whether nothing of `hwnd`'s client area can be seen: it's minimised, hidden, cloaked (on another virtual desktop)
/// or covered all over by other windows (see the module's notes). False when it can't tell.
pub fn hidden(hwnd: Hwnd) -> bool {
    let h = hwnd.get();
    unsafe {
        if IsIconic(h).as_bool() || !IsWindowVisible(h).as_bool() || cloaked(h) {
            return true;
        }
    }
    let Some(area) = client_area(h) else {
        return false;
    };
    let mut above = Vec::new();
    let mut w = h;
    for _ in 0..MAX_WINDOWS {
        match unsafe { GetWindow(w, GW_HWNDPREV) } {
            Ok(prev) if !prev.is_invalid() => w = prev,
            _ => break,
        }
        if let Some(cover) = window(w).cover() {
            above.push(cover);
        }
    }
    hidden_by(area, &screens(), above)
}

/// Every screen's rectangle, in physical pixels; empty if Windows couldn't list them.
fn screens() -> Vec<Bounds> {
    unsafe extern "system" fn add(_: HMONITOR, _: HDC, r: *mut RECT, data: LPARAM) -> BOOL {
        // SAFETY: `data` is the Vec below, alive for the whole call; `r` is the monitor's rectangle.
        unsafe {
            let list = &mut *(data.0 as *mut Vec<Bounds>);
            if let Some(r) = r.as_ref() {
                list.push((*r).into());
            }
        }
        true.into()
    }
    let mut list: Vec<Bounds> = Vec::new();
    let ok = unsafe {
        EnumDisplayMonitors(None, None, Some(add), LPARAM(&mut list as *mut Vec<Bounds> as isize))
    };
    if !ok.as_bool() {
        list.clear();
    }
    list
}

/// Whether a window class is the taskbar's.
fn is_taskbar(class: &str) -> bool {
    TASKBARS.contains(&class)
}

fn class_name(w: HWND) -> String {
    let mut name = [0u16; 64];
    let n = unsafe { GetClassNameW(w, &mut name) };
    String::from_utf16_lossy(&name[..n.clamp(0, 64) as usize])
}

/// What [`Window::cover`] needs to know about `w`, from Windows. The cheap answers come first and end it early.
fn window(w: HWND) -> Window {
    let mut info = Window::default();
    unsafe {
        info.visible = IsWindowVisible(w).as_bool();
        if !info.visible {
            return info;
        }
        info.minimized = IsIconic(w).as_bool();
        let ex = GetWindowLongPtrW(w, GWL_EXSTYLE) as u32;
        info.click_through = ex & WS_EX_TRANSPARENT.0 != 0;
        info.tool = ex & WS_EX_TOOLWINDOW.0 != 0 && !is_taskbar(&class_name(w));
        if info.minimized || info.click_through || info.tool {
            return info;
        }
        if ex & WS_EX_LAYERED.0 != 0 {
            let mut alpha = 0u8;
            let mut flags = LAYERED_WINDOW_ATTRIBUTES_FLAGS(0);
            info.layered = Some(
                GetLayeredWindowAttributes(w, None, Some(&mut alpha), Some(&mut flags))
                    .ok()
                    .map(|_| Layered {
                        alpha: (flags.0 & LWA_ALPHA.0 != 0).then_some(alpha),
                        color_key: flags.0 & LWA_COLORKEY.0 != 0,
                    }),
            );
        }
        // the shape's box is in window coordinates: from the corner of the window's whole rectangle
        let mut shape = RECT::default();
        let kind = GetWindowRgnBox(w, &mut shape);
        let mut at = RECT::default();
        info.shape = if kind == RGN_ERROR {
            Shape::None
        } else if kind == SIMPLEREGION && GetWindowRect(w, &mut at).is_ok() {
            Shape::Rect(Bounds::new(
                at.left + shape.left,
                at.top + shape.top,
                at.left + shape.right,
                at.top + shape.bottom,
            ))
        } else {
            Shape::Other
        };
        info.cloaked = cloaked(w);
        let mut frame = RECT::default();
        info.frame = dwm_get(w, DWMWA_EXTENDED_FRAME_BOUNDS, &mut frame).then(|| frame.into());
    }
    info
}

/// The client area on screen, in physical pixels (String's window is per-monitor DPI aware, as DWM's bounds are).
fn client_area(h: HWND) -> Option<Bounds> {
    let mut r = RECT::default();
    unsafe { GetClientRect(h, &mut r) }.ok()?;
    let mut origin = POINT::default();
    if !unsafe { ClientToScreen(h, &mut origin) }.as_bool() {
        return None;
    }
    Some(Bounds::new(
        origin.x + r.left,
        origin.y + r.top,
        origin.x + r.right,
        origin.y + r.bottom,
    ))
}

fn cloaked(h: HWND) -> bool {
    let mut cloak = 0u32;
    dwm_get(h, DWMWA_CLOAKED, &mut cloak) && cloak != 0
}

fn dwm_get<T>(h: HWND, attribute: DWMWINDOWATTRIBUTE, value: &mut T) -> bool {
    unsafe {
        DwmGetWindowAttribute(
            h,
            attribute,
            value as *mut T as *mut _,
            size_of::<T>() as u32,
        )
    }
    .is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_window::TestWindow;

    fn b(l: i32, t: i32, r: i32, bm: i32) -> Bounds {
        Bounds::new(l, t, r, bm)
    }

    #[test]
    fn one_window_over_all_of_it_hides_it() {
        assert!(hidden_by(b(100, 100, 900, 700), &[], [b(0, 0, 1920, 1080)]));
        assert!(hidden_by(b(100, 100, 900, 700), &[], [b(100, 100, 900, 700)]));
    }

    #[test]
    fn a_strip_left_showing_keeps_it_showing() {
        // one pixel at each edge in turn
        for cover in [
            b(101, 100, 900, 700),
            b(100, 101, 900, 700),
            b(100, 100, 899, 700),
            b(100, 100, 900, 699),
        ] {
            assert!(!hidden_by(b(100, 100, 900, 700), &[], [cover]), "{cover:?}");
        }
        // a hole in the middle
        let around = [
            b(0, 0, 1000, 400),
            b(0, 401, 1000, 800),
            b(0, 0, 500, 800),
            b(501, 0, 1000, 800),
        ];
        assert!(!hidden_by(b(100, 100, 900, 700), &[], around));
    }

    #[test]
    fn windows_side_by_side_can_hide_it_together() {
        let area = b(0, 0, 1920, 1040);
        let halves = [b(0, 0, 960, 1040), b(960, 0, 1920, 1040)];
        assert!(hidden_by(area, &[], halves));
        let quarters = [
            b(0, 0, 960, 520),
            b(960, 520, 1920, 1040),
            b(960, 0, 1920, 520),
            b(0, 520, 960, 1040),
        ];
        assert!(hidden_by(area, &[], quarters));
        assert!(!hidden_by(area, &[], quarters[..3].iter().copied()));
    }

    #[test]
    fn nothing_above_or_nothing_to_hide() {
        assert!(!hidden_by(b(0, 0, 800, 600), &[], []));
        assert!(!hidden_by(b(0, 0, 800, 600), &[], [b(900, 0, 1000, 600), b(5, 5, 5, 400)]));
        // an empty client area (a window shrunk to its title bar) is never "hidden"
        assert!(!hidden_by(b(10, 10, 10, 300), &[], [b(0, 0, 1000, 1000)]));
    }

    #[test]
    fn too_many_pieces_counts_as_showing() {
        // a comb of thin covers leaves more slivers than are followed, so the window over everything comes too late
        let area = b(0, 0, 4000, 4000);
        let comb = (0..1000).map(|i| b(i * 2, 0, i * 2 + 1, 2000));
        let all = std::iter::once(b(0, 0, 4000, 4000));
        assert!(!hidden_by(area, &[], comb.clone().chain(all.clone())));
        // with fewer teeth it's followed to the end
        assert!(hidden_by(area, &[], comb.take(100).chain(all)));
    }

    #[test]
    fn what_lies_off_every_screen_is_unseen() {
        // two screens side by side, the taskbar along the first one's bottom
        let screens = [b(0, 0, 1920, 1080), b(1920, 0, 3840, 1080)];
        let browser = b(0, 0, 1920, 1032);
        let taskbar = b(0, 1032, 1920, 1080);
        // a window reaching under the taskbar and past the bottom of the screen
        let area = b(225, 127, 1609, 1084);
        assert!(hidden_by(area, &screens, [browser, taskbar]));
        assert!(!hidden_by(area, &screens, [browser]), "the strip under the taskbar");
        assert!(!hidden_by(area, &[], [browser, taskbar]), "screens unknown: the edge past the bottom counts");
        // across both screens, covered on each
        let wide = b(1500, 100, 2500, 900);
        assert!(hidden_by(wide, &screens, [browser, b(1920, 0, 3840, 1032)]));
        assert!(!hidden_by(wide, &screens, [browser]));
        // off every screen
        assert!(hidden_by(b(-3000, 0, -2000, 500), &screens, []));
        // partly in the gap a taller screen leaves beside a shorter one
        let tall = [b(0, 0, 1920, 1440), b(1920, 0, 3840, 1080)];
        assert!(hidden_by(b(2000, 1000, 2400, 1300), &tall, [b(1920, 0, 3840, 1080)]));
        assert!(!hidden_by(b(1800, 1000, 2400, 1300), &tall, [b(1920, 0, 3840, 1080)]));
    }

    #[test]
    fn the_taskbar_is_the_one_tool_window_that_covers() {
        assert!(is_taskbar("Shell_TrayWnd"));
        assert!(is_taskbar("Shell_SecondaryTrayWnd"));
        for other in ["tooltips_class32", "Shell_TrayWnd2", "#32768", ""] {
            assert!(!is_taskbar(other), "{other}");
        }
    }

    #[test]
    fn the_screens_can_be_read() {
        let s = screens();
        assert!(!s.is_empty() && s.iter().all(|r| !r.is_empty()), "{s:?}");
    }

    fn plain() -> Window {
        Window {
            visible: true,
            frame: Some(b(0, 0, 800, 600)),
            ..Default::default()
        }
    }

    #[test]
    fn only_a_solid_window_covers() {
        assert_eq!(plain().cover(), Some(b(0, 0, 800, 600)));
        let not = [
            Window { visible: false, ..plain() },
            Window { minimized: true, ..plain() },
            Window { cloaked: true, ..plain() },
            Window { click_through: true, ..plain() },
            Window { tool: true, ..plain() },
            Window { shape: Shape::Other, ..plain() },
            Window { shape: Shape::Rect(b(900, 0, 1000, 600)), ..plain() },
            Window { frame: None, ..plain() },
            Window { frame: Some(b(5, 5, 5, 600)), ..plain() },
            // per-pixel alpha: can't be asked
            Window { layered: Some(None), ..plain() },
            Window {
                layered: Some(Some(Layered { alpha: Some(254), color_key: false })),
                ..plain()
            },
            Window {
                layered: Some(Some(Layered { alpha: None, color_key: true })),
                ..plain()
            },
        ];
        for w in not {
            assert_eq!(w.cover(), None, "{w:?}");
        }
        // a shape of one rectangle: only that part covers
        let bar = Window { shape: Shape::Rect(b(0, 552, 1920, 600)), ..plain() };
        assert_eq!(bar.cover(), Some(b(0, 552, 800, 600)));
        // layered but drawn solid
        for l in [
            Layered { alpha: Some(255), color_key: false },
            Layered { alpha: None, color_key: false },
        ] {
            let w = Window { layered: Some(Some(l)), ..plain() };
            assert!(w.cover().is_some(), "{w:?}");
        }
    }

    #[test]
    fn a_window_never_shown_is_hidden() {
        // The tests' own window is never shown: nothing of it can be seen.
        let w = TestWindow::new();
        assert!(hidden(w.hwnd));
        let read = window(w.hwnd.get());
        assert!(!read.visible);
        assert_eq!(read.cover(), None);
    }
}
