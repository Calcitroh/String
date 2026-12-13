//! Gaming & fullscreen protection + low OS thread priority for background audio analysis.

/// Lower the current background worker thread's priority so audio playback and games always win.
pub fn lower_thread_priority() {
    #[cfg(windows)]
    unsafe {
        use windows::Win32::System::Threading::{
            GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL,
        };
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL);
    }
}

/// True while Windows reports a fullscreen 3D game or busy fullscreen app (`QUNS_RUNNING_D3D_FULL_SCREEN` / `QUNS_BUSY`).
pub fn is_gaming_or_fullscreen() -> bool {
    #[cfg(windows)]
    unsafe {
        use windows::Win32::UI::Shell::{
            QUNS_BUSY, QUNS_RUNNING_D3D_FULL_SCREEN, SHQueryUserNotificationState,
        };
        match SHQueryUserNotificationState() {
            Ok(state) => state == QUNS_RUNNING_D3D_FULL_SCREEN || state == QUNS_BUSY,
            Err(_) => false,
        }
    }
    #[cfg(not(windows))]
    {
        false
    }
}
