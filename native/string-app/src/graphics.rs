//! How String's window asks for the graphics card, and the ways back when DirectX 12 doesn't work.
//!
//! DirectX 12 on a real graphics card comes first: on Windows it opens sooner than Vulkan (what wgpu picks on its own)
//! and reserves far less memory. A PC where it can't start gets Vulkan or OpenGL, and one with neither (a virtual
//! machine without a graphics card) DirectX 12's software renderer. A failure to start comes back from eframe before
//! String's app is made, so the next try still has everything. DirectX 12 can also start and then never show a
//! frame (a broken driver): when its frames keep failing, String leaves `graphics-fallback.txt` in the data folder
//! and starts on Vulkan or OpenGL for the next 30 days.
use egui_wgpu::wgpu;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};
use string_platform::errors_log::ErrorLog;

/// The note that DirectX 12 couldn't show frames on this PC.
pub const MARK: &str = "graphics-fallback.txt";
/// How long the note holds: a driver update may have fixed it.
const MARK_FOR: Duration = Duration::from_secs(30 * 24 * 60 * 60);
/// Failed frames within `WINDOW` that mean DirectX 12 isn't showing anything (a working window fails a frame now
/// and then, never most of them).
const FAILURES: u32 = 120;
const WINDOW: Duration = Duration::from_secs(10);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Try {
    /// DirectX 12 on a graphics card, never its software renderer.
    Dx12Card,
    VulkanOrGl,
    /// DirectX 12's software renderer (WARP), picked by name: wgpu's own choice would take the card again.
    Dx12Software,
    /// The backends `WGPU_BACKEND` names, wgpu choosing the card.
    Chosen(wgpu::Backends),
}
impl Try {
    pub fn backends(self) -> wgpu::Backends {
        match self {
            Try::Dx12Card | Try::Dx12Software => wgpu::Backends::DX12,
            Try::VulkanOrGl => wgpu::Backends::VULKAN | wgpu::Backends::GL,
            Try::Chosen(b) => b,
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Try::Dx12Card => "DirectX 12",
            Try::VulkanOrGl => "Vulkan and OpenGL",
            Try::Dx12Software => "DirectX 12's software renderer",
            Try::Chosen(_) => "WGPU_BACKEND's choice",
        }
    }
}

/// The tries in order: DirectX 12 first unless a recent note says it couldn't show frames here.
pub fn tries(marked: bool) -> &'static [Try] {
    if marked {
        &[Try::VulkanOrGl, Try::Dx12Software]
    } else {
        &[Try::Dx12Card, Try::VulkanOrGl, Try::Dx12Software]
    }
}
/// Whether the data folder holds a note younger than 30 days.
pub fn marked(data: &Path, now: SystemTime) -> bool {
    std::fs::metadata(data.join(MARK))
        .and_then(|m| m.modified())
        .is_ok_and(|at| now.duration_since(at).is_ok_and(|age| age < MARK_FOR) || at > now)
}

/// The best graphics card that can show String's window (the low-power one first when `WGPU_POWER_PREF` asks for
/// it, as wgpu's own choice does); an error when there's only a software renderer.
fn card(
    adapters: &[wgpu::Adapter],
    surface: Option<&wgpu::Surface<'_>>,
) -> Result<wgpu::Adapter, String> {
    let low = wgpu::PowerPreference::from_env() == Some(wgpu::PowerPreference::LowPower);
    adapters
        .iter()
        .filter(|a| surface.is_none_or(|s| a.is_surface_supported(s)))
        .filter_map(|a| Some((rank(a.get_info().device_type, low)?, a)))
        .min_by_key(|(r, _)| *r)
        .map(|(_, a)| a.clone())
        .ok_or_else(|| "no graphics card, only a software renderer".to_owned())
}
fn rank(kind: wgpu::DeviceType, low_power: bool) -> Option<u8> {
    match kind {
        wgpu::DeviceType::DiscreteGpu => Some(if low_power { 1 } else { 0 }),
        wgpu::DeviceType::IntegratedGpu => Some(if low_power { 0 } else { 1 }),
        wgpu::DeviceType::VirtualGpu => Some(2),
        wgpu::DeviceType::Other => Some(3),
        wgpu::DeviceType::Cpu => None,
    }
}
/// DirectX 12's software renderer, when it can show String's window.
fn software(
    adapters: &[wgpu::Adapter],
    surface: Option<&wgpu::Surface<'_>>,
) -> Result<wgpu::Adapter, String> {
    adapters
        .iter()
        .find(|a| {
            a.get_info().device_type == wgpu::DeviceType::Cpu
                && surface.is_none_or(|s| a.is_surface_supported(s))
        })
        .cloned()
        .ok_or_else(|| "no software renderer".to_owned())
}

/// Failed frames counted in windows of `WINDOW`.
#[derive(Debug, Default)]
pub struct Failures {
    since: Option<Instant>,
    count: u32,
    noted: bool,
    /// The note is written (once, whatever wrote it).
    written: bool,
}
impl Failures {
    /// One more failed frame; true the first time they're too many.
    pub fn note(&mut self, now: Instant) -> bool {
        if self.since.is_none_or(|s| now.duration_since(s) > WINDOW) {
            self.since = Some(now);
            self.count = 0;
        }
        self.count += 1;
        if self.count >= FAILURES && !self.noted {
            self.noted = true;
            return true;
        }
        false
    }
}

/// Watches DirectX 12's frames, and writes the note when they keep failing.
pub struct Watch {
    failures: Mutex<Failures>,
    data: PathBuf,
    log: Arc<ErrorLog>,
}
impl Watch {
    pub fn new(data: &Path, log: Arc<ErrorLog>) -> Arc<Self> {
        Arc::new(Self {
            failures: Mutex::new(Failures::default()),
            data: data.to_path_buf(),
            log,
        })
    }
    fn failed(&self, status: &wgpu::CurrentSurfaceTexture) {
        let many = self
            .failures
            .lock()
            .is_ok_and(|mut f| f.note(Instant::now()));
        if many {
            self.note(&format!("its frames keep failing ({status:?})"));
        }
    }
    /// The graphics device stopped working (a driver error, a card that reset): the window can't draw again, and the
    /// next start shouldn't try DirectX 12. A device String itself lets go of (closing) is no failure.
    pub fn device_lost(&self, reason: wgpu::DeviceLostReason, message: &str) {
        if reason == wgpu::DeviceLostReason::Unknown {
            self.note(&format!("its graphics device was lost ({message})"));
        }
    }
    fn note(&self, what: &str) {
        let first = self
            .failures
            .lock()
            .is_ok_and(|mut f| !std::mem::replace(&mut f.written, true));
        if !first {
            return;
        }
        let why = format!(
            "DirectX 12 started but {what}; String starts on Vulkan or OpenGL for the next 30 days. Delete this file \
             to try DirectX 12 again sooner.\r\n"
        );
        if let Err(e) = std::fs::write(self.data.join(MARK), &why) {
            self.log.write("graphics", e);
        }
        self.log.write("graphics", why.trim_end());
    }
}

/// egui's setup for one try: the fastest card (a real one for `Dx12Card`), the device told to favour memory over
/// allocation speed, and `watch` hearing of the frames that fail. `broken` makes the try fail (self-tests only).
pub fn config(t: Try, watch: Option<Arc<Watch>>, broken: bool) -> egui_wgpu::WgpuConfiguration {
    // Give only the normal hardware attempt a one-shot preference. Explicit
    // backends, software and retry paths must retain the full adapter list.
    let preferred = (t == Try::Dx12Card && !broken).then(|| {
        if wgpu::PowerPreference::from_env() == Some(wgpu::PowerPreference::LowPower) {
            wgpu::DeviceType::IntegratedGpu
        } else {
            wgpu::DeviceType::DiscreteGpu
        }
    });
    wgpu::hal::dx12::prefer_next_hardware_adapter(preferred);
    let mut setup = egui_wgpu::WgpuSetupCreateNew::without_display_handle();
    setup.instance_descriptor.backends = if broken {
        wgpu::Backends::empty()
    } else {
        t.backends()
    };
    match t {
        Try::Dx12Card => setup.native_adapter_selector = Some(Arc::new(card)),
        Try::Dx12Software => setup.native_adapter_selector = Some(Arc::new(software)),
        Try::VulkanOrGl | Try::Chosen(_) => {}
    }
    let device = setup.device_descriptor.clone();
    setup.device_descriptor = Arc::new(move |adapter| {
        let mut d = device(adapter);
        d.memory_hints = wgpu::MemoryHints::MemoryUsage;
        if adapter.get_info().backend == wgpu::Backend::Dx12 {
            // DX12 preallocates this heap. Each egui texture needs three
            // slots. Even a full cover cache uses only about 2,100, plus
            // transient uploads and other screens. Keep ample headroom.
            d.required_limits.max_non_sampler_bindings = 16_384;
        }
        d
    });
    let base = egui_wgpu::WgpuConfiguration::default();
    let egui_own = base.on_surface_status.clone();
    let on_surface_status: Arc<
        dyn Fn(&wgpu::CurrentSurfaceTexture) -> egui_wgpu::SurfaceErrorAction + Send + Sync,
    > = match watch {
        Some(watch) => Arc::new(move |status| {
            // resizing and a hidden window aren't failures
            if !matches!(
                status,
                wgpu::CurrentSurfaceTexture::Outdated | wgpu::CurrentSurfaceTexture::Occluded
            ) {
                watch.failed(status);
            }
            egui_own(status)
        }),
        None => egui_own,
    };
    egui_wgpu::WgpuConfiguration {
        surface: egui_wgpu::SurfaceConfig {
            present_mode: wgpu::PresentMode::Fifo,
            desired_maximum_frame_latency: Some(if t == Try::Dx12Card { 1 } else { 2 }),
        },
        wgpu_setup: egui_wgpu::WgpuSetup::CreateNew(setup),
        on_surface_status,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dx12_comes_first_with_two_ways_back() {
        assert_eq!(
            tries(false),
            [Try::Dx12Card, Try::VulkanOrGl, Try::Dx12Software]
        );
        assert_eq!(tries(true), [Try::VulkanOrGl, Try::Dx12Software]);
        assert!(!tries(true).contains(&Try::Dx12Card));
    }

    #[test]
    fn a_software_renderer_is_no_graphics_card() {
        use wgpu::DeviceType::*;
        for low in [false, true] {
            assert_eq!(rank(Cpu, low), None);
            assert!(rank(IntegratedGpu, low) < rank(Other, low));
        }
        assert!(rank(DiscreteGpu, false) < rank(IntegratedGpu, false));
        // WGPU_POWER_PREF=low: the integrated card first, as wgpu's own choice
        assert!(rank(IntegratedGpu, true) < rank(DiscreteGpu, true));
    }

    #[test]
    fn a_lost_device_is_noted_once_and_closing_is_not_a_loss() {
        let dir = std::env::temp_dir().join(format!("string-graphics-lost-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let log = Arc::new(ErrorLog::new(&dir));
        let w = Watch::new(&dir, log);
        w.device_lost(wgpu::DeviceLostReason::Destroyed, "closing");
        assert!(!dir.join(MARK).exists());
        w.device_lost(wgpu::DeviceLostReason::Unknown, "driver reset");
        let first = std::fs::read_to_string(dir.join(MARK)).unwrap();
        assert!(first.contains("driver reset"));
        w.device_lost(wgpu::DeviceLostReason::Unknown, "again");
        assert_eq!(std::fs::read_to_string(dir.join(MARK)).unwrap(), first);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn many_failed_frames_in_a_row_are_noted_once() {
        let mut f = Failures::default();
        let t0 = Instant::now();
        for i in 0..FAILURES - 1 {
            assert!(!f.note(t0 + Duration::from_millis(u64::from(i) * 16)));
        }
        assert!(f.note(t0 + Duration::from_secs(2)));
        assert!(
            !f.note(t0 + Duration::from_secs(3)),
            "the note is written once"
        );
    }

    #[test]
    fn a_failed_frame_now_and_then_is_no_failure() {
        let mut f = Failures::default();
        let t0 = Instant::now();
        // one a second for ten minutes
        for i in 0..600 {
            assert!(!f.note(t0 + Duration::from_secs(i)));
        }
    }

    #[test]
    fn the_note_holds_for_thirty_days() {
        let dir = std::env::temp_dir().join(format!("string-graphics-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let now = SystemTime::now();
        assert!(!marked(&dir, now));
        std::fs::write(dir.join(MARK), "x").unwrap();
        assert!(marked(&dir, now));
        assert!(!marked(&dir, now + MARK_FOR + Duration::from_secs(60)));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
