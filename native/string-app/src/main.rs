#![windows_subsystem = "windows"]
/// mimalloc instead of Windows' heap: scanning, loading the library and drawing allocate a lot of small, short-lived
/// things, and it hands them out faster.
#[global_allocator]
static ALLOCATOR: mimalloc::MiMalloc = mimalloc::MiMalloc;
mod add_work;
pub mod app;
#[cfg(test)]
mod checks;
pub mod genres;
pub mod integration;
pub mod model;
pub mod platform;
pub mod playback;
pub mod player_bar;
mod playlist_add;
pub mod route;
pub mod scan;
pub mod screens;
pub mod services;
pub mod shell;
pub mod smoke;
pub mod storage;
pub mod theme;
pub mod ui;
pub mod view;
pub mod viz;
use std::{
    cell::RefCell,
    ffi::OsString,
    path::{Path, PathBuf},
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicI32, Ordering},
    },
};
pub type Error = Box<dyn std::error::Error + Send + Sync>;
pub struct Args {
    pub root: PathBuf,
    pub explicit: bool,
    pub smoke: Option<PathBuf>,
    pub quit: bool,
    /// Absolute path arguments. A first instance keeps the existing ones after its worker checks them.
    pub add: Option<Vec<PathBuf>>,
    pub playlist: Option<String>,
}
#[derive(Debug)]
struct PlaylistUsage;
impl std::fmt::Display for PlaylistUsage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Usage: String --add --playlist <non-empty name> <path>...")
    }
}
impl std::error::Error for PlaylistUsage {}
fn resolved(path: &Path) -> std::io::Result<PathBuf> {
    if path.exists() {
        return path.canonicalize();
    }
    let absolute = std::path::absolute(path)?;
    let parent = absolute.parent().ok_or(std::io::ErrorKind::InvalidInput)?;
    Ok(resolved(parent)?.join(
        absolute
            .file_name()
            .ok_or(std::io::ErrorKind::InvalidInput)?,
    ))
}
impl Args {
    fn parse() -> Result<Self, Error> {
        Self::options(std::env::args_os().skip(1))
    }
    /// The arguments of a first instance, after its worker has checked the locations.
    #[cfg(test)]
    pub(crate) fn parse_from(args: impl IntoIterator<Item = OsString>) -> Result<Self, Error> {
        let mut args = Self::options(args)?;
        if let Some(paths) = args.add.take() {
            args.add = Some(
                add_work::classify(paths)
                    .into_iter()
                    .map(|l| l.path)
                    .collect(),
            );
        }
        Ok(args)
    }
    fn options(args: impl IntoIterator<Item = OsString>) -> Result<Self, Error> {
        let mut args = args.into_iter().peekable();
        let (mut root, mut out, mut smoke) = (None, None, false);
        let mut quit = false;
        let mut add: Option<Vec<PathBuf>> = None;
        let mut playlist = None;
        while let Some(k) = args.next() {
            match k.to_str() {
                Some("--smoke-test") => smoke = true,
                Some("--quit") => quit = true,
                // every argument up to the next option: no absolute path starts with "--"
                Some("--add" | "--playlist") => {
                    if k == "--playlist" {
                        if add.is_none() || playlist.is_some() {
                            return Err(PlaylistUsage.into());
                        }
                        let name = args
                            .next()
                            .and_then(|n| n.into_string().ok())
                            .ok_or(PlaylistUsage)?;
                        let name = name.trim();
                        if name.is_empty() {
                            return Err(PlaylistUsage.into());
                        }
                        playlist = Some(name.to_owned());
                    }
                    let list = add.get_or_insert_with(Vec::new);
                    while let Some(p) = args.next_if(|a| !a.to_string_lossy().starts_with("--")) {
                        // one that can't be made absolute (an empty one) is skipped, as a missing one is
                        if !p.is_empty()
                            && let Ok(p) = std::path::absolute(PathBuf::from(p))
                        {
                            list.push(p);
                        }
                    }
                }
                Some("--data") => {
                    root = Some(PathBuf::from(
                        args.next().ok_or("Missing --data directory")?,
                    ))
                }
                Some("--out") => {
                    out = Some(PathBuf::from(args.next().ok_or("Missing --out directory")?))
                }
                _ => {
                    return Err(
                        "Usage: String [--quit] [--data <dir>] [--smoke-test --out <dir>] [--add [--playlist <name>] <path>...]"
                            .into(),
                    );
                }
            }
        }
        if playlist.is_some() && add.as_ref().is_none_or(Vec::is_empty) {
            return Err(PlaylistUsage.into());
        }
        let explicit = root.is_some();
        let default = string_core::data::default_data_dir().ok_or("Missing profile location")?;
        let root = root.unwrap_or_else(|| default.clone());
        if smoke {
            let out = out.ok_or("Smoke mode requires --out")?;
            if !explicit {
                return Err("Smoke mode requires --data".into());
            }
            let real = resolved(default.parent().ok_or("Invalid profile location")?)?
                .join("String")
                .to_string_lossy()
                .to_lowercase();
            for p in [&root, &out] {
                if Path::new(&resolved(p)?.to_string_lossy().to_lowercase()).starts_with(&real) {
                    return Err(
                        "Smoke mode requires an isolated profile and output directory".into(),
                    );
                }
            }
            std::fs::create_dir_all(&out)?;
            return Ok(Self {
                root,
                explicit,
                smoke: Some(out),
                quit,
                add,
                playlist,
            });
        }
        if out.is_some() {
            return Err("--out requires --smoke-test".into());
        }
        Ok(Self {
            root,
            explicit,
            smoke: None,
            quit,
            add,
            playlist,
        })
    }
}
fn run() -> Result<i32, Error> {
    let mut args = Args::parse()?;
    let auto = args.smoke.is_some();
    let mut startup_adds = None;
    let start = if !args.quit
        && let Some(paths) = &args.add
    {
        use string_platform::instance::Names;
        let names = if auto {
            Names::smoke()
        } else {
            Names::string()
        };
        playlist_add::claim(
            &names,
            args.playlist.as_deref(),
            paths,
            std::time::Duration::from_secs(5),
            || Ok(startup_adds.insert(add_work::Adds::new()?).input.clone()),
        )?
    } else {
        platform::claim(&args)?
    };
    let mut instance = match start {
        platform::Start::Run(instance) => instance,
        platform::Start::Done(code) => return Ok(code),
    };
    let adds = if let Some(mut adds) = startup_adds {
        let paths = adds.finish_startup()?;
        if paths.is_empty() && adds.close_if_idle() {
            return Ok(0);
        }
        args.add = Some(paths);
        adds
    } else {
        let adds = add_work::Adds::new()?;
        let input = adds.input.clone();
        instance.route_adds(move |name, paths, bytes| input.submit(name, paths, bytes));
        adds
    };
    std::fs::create_dir_all(&args.root)?;
    let log = Arc::new(string_platform::errors_log::ErrorLog::new(&args.root));
    string_platform::errors_log::log_panics(log.clone());
    let mut platform = platform::Platform::new(instance, &args, log.clone());
    platform.take_added(); // the classified startup batch owns these paths
    let exit = Arc::new(AtomicI32::new(i32::from(auto)));
    let result = exit.clone();
    let viewport = platform.configure(
        egui::ViewportBuilder::default()
            .with_inner_size([1400., 880.])
            .with_min_inner_size([820., 520.])
            .with_visible(false)
            .with_icon(
                eframe::icon_data::from_png_bytes(include_bytes!("../assets/String.png"))
                    .unwrap_or_default(),
            ),
    );
    // A window whose graphics can't start fails before the app is made, so the second try still has everything.
    let pending = Rc::new(RefCell::new(Some((args, platform, adds, exit))));
    let open = |backends| {
        let pending = pending.clone();
        eframe::run_native(
            "String",
            eframe::NativeOptions {
                renderer: eframe::Renderer::Wgpu,
                centered: false,
                persist_window: false,
                viewport: viewport.clone(),
                wgpu_options: graphics(backends),
                ..Default::default()
            },
            Box::new(move |cc| {
                let (args, platform, adds, exit) = pending
                    .borrow_mut()
                    .take()
                    .ok_or("String's window was made twice")?;
                Ok(Box::new(app::App::new(cc, args, platform, adds, exit)?))
            }),
        )
    };
    use egui_wgpu::wgpu::Backends;
    // WGPU_BACKEND, when set, decides alone. A self-test can make DirectX 12 fail to try the way back.
    let chosen = Backends::from_env();
    let first = chosen.unwrap_or(
        if auto && std::env::var_os("STRING_SMOKE_GRAPHICS").is_some_and(|v| v == "no-dx12") {
            Backends::empty()
        } else {
            Backends::DX12
        },
    );
    let mut outcome = open(first);
    if let Err(eframe::Error::Wgpu(why)) = &outcome
        && chosen.is_none()
        && pending.borrow().is_some()
    {
        log.write(
            "graphics",
            format!("DirectX 12 didn't start ({why}); trying Vulkan and OpenGL"),
        );
        outcome = open(Backends::VULKAN | Backends::GL);
    }
    outcome.map_err(|e| {
        log.write("startup", &e);
        e.to_string()
    })?;
    Ok(result.load(Ordering::Acquire))
}
/// How the window asks for the graphics card. DirectX 12 first: on Windows it opens sooner than Vulkan (what wgpu
/// picks on its own) and reserves far less memory; a PC where it can't start gets Vulkan or OpenGL. The rest is
/// egui's own setup (the fastest card, its device limits), with the device told to favour memory over allocation speed.
fn graphics(backends: egui_wgpu::wgpu::Backends) -> egui_wgpu::WgpuConfiguration {
    use egui_wgpu::wgpu;
    let mut setup = egui_wgpu::WgpuSetupCreateNew::without_display_handle();
    setup.instance_descriptor.backends = backends;
    let device = setup.device_descriptor.clone();
    setup.device_descriptor = Arc::new(move |adapter| wgpu::DeviceDescriptor {
        memory_hints: wgpu::MemoryHints::MemoryUsage,
        ..device(adapter)
    });
    egui_wgpu::WgpuConfiguration {
        surface: egui_wgpu::SurfaceConfig {
            present_mode: wgpu::PresentMode::Fifo,
            desired_maximum_frame_latency: Some(2),
        },
        wgpu_setup: egui_wgpu::WgpuSetup::CreateNew(setup),
        ..Default::default()
    }
}
fn main() {
    match run() {
        Ok(code) => std::process::exit(code),
        Err(e) => {
            eprintln!("{e}");
            std::process::exit(if e.is::<PlaylistUsage>() { 2 } else { 1 })
        }
    }
}
