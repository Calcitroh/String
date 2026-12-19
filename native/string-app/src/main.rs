#![windows_subsystem = "windows"]
/// mimalloc instead of Windows' heap: scanning, loading the library and drawing allocate a lot of small, short-lived
/// things, and it hands them out faster.
#[global_allocator]
static ALLOCATOR: mimalloc::MiMalloc = mimalloc::MiMalloc;
mod accounts;
mod add_work;
pub mod app;
#[cfg(test)]
mod checks;
pub mod genres;
pub mod graphics;
pub mod integration;
pub mod model;
pub mod platform;
pub mod playback;
pub mod player_bar;
mod playlist_add;
pub mod playlist_art;
pub mod playlist_tree;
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
    pub(crate) fn profile_pilot(&self) -> bool {
        cfg!(feature = "profile-pilot") && self.explicit && self.smoke.is_none()
    }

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
        if cfg!(feature = "profile-pilot") && !smoke {
            if !explicit || quit || add.is_some() {
                return Err("The private pilot requires --data <disposable directory>.".into());
            }
            let actual = resolved(&root)?.to_string_lossy().to_lowercase();
            let live = resolved(&default)?.to_string_lossy().to_lowercase();
            let actual = Path::new(&actual);
            let live = Path::new(&live);
            if actual.starts_with(live) || live.starts_with(actual) {
                return Err("The private pilot cannot use the installed String library.".into());
            }
        }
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
    playlist_art::set_root(&args.root);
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
    // A window whose graphics can't start fails before the app is made, so the next try still has everything.
    let root = args.root.clone();
    let pending = Rc::new(RefCell::new(Some((args, platform, adds, exit))));
    let open = |t: graphics::Try, watch: Option<Arc<graphics::Watch>>, broken: bool| {
        let pending = pending.clone();
        eframe::run_native(
            "String",
            eframe::NativeOptions {
                renderer: eframe::Renderer::Wgpu,
                centered: false,
                persist_window: false,
                viewport: viewport.clone(),
                wgpu_options: graphics::config(t, watch.clone(), broken),
                ..Default::default()
            },
            Box::new(move |cc| {
                let (args, platform, adds, exit) = pending
                    .borrow_mut()
                    .take()
                    .ok_or("String's window was made twice")?;
                if let (Some(watch), Some(rs)) = (watch, cc.wgpu_render_state.as_ref()) {
                    rs.device.set_device_lost_callback(move |reason, message| {
                        watch.device_lost(reason, &message)
                    });
                }
                Ok(Box::new(app::App::new(cc, args, platform, adds, exit)?))
            }),
        )
    };
    // WGPU_BACKEND, when set, decides alone. A self-test can make the first try fail to try the way back.
    let outcome = if let Some(chosen) = egui_wgpu::wgpu::Backends::from_env() {
        open(graphics::Try::Chosen(chosen), None, false)
    } else {
        let broken =
            auto && std::env::var_os("STRING_SMOKE_GRAPHICS").is_some_and(|v| v == "no-dx12");
        let tries = graphics::tries(graphics::marked(&root, std::time::SystemTime::now()));
        let mut outcome = Ok(());
        for (n, &t) in tries.iter().enumerate() {
            let watch =
                (t == graphics::Try::Dx12Card).then(|| graphics::Watch::new(&root, log.clone()));
            outcome = open(t, watch, broken && n == 0);
            match &outcome {
                Err(eframe::Error::Wgpu(why)) if pending.borrow().is_some() => {
                    if let Some(next) = tries.get(n + 1) {
                        log.write(
                            "graphics",
                            format!("{} didn't start ({why}); trying {}", t.name(), next.name()),
                        );
                    }
                }
                _ => break,
            }
        }
        outcome
    };
    outcome.map_err(|e| {
        log.write("startup", &e);
        e.to_string()
    })?;
    Ok(result.load(Ordering::Acquire))
}
// The pinned mimalloc 3.3.2 normally commits an entire medium/large
// allocator page for the first object. Request physical backing in smaller
// increments. Leave environment overrides and other allocator versions alone.
fn configure_heap() {
    use std::ffi::{c_int, c_long};
    unsafe extern "C" {
        fn mi_version() -> c_int;
        fn mi_option_set_default(option: c_int, value: c_long);
    }
    // mimalloc v3/include/mimalloc.h, mi_option_page_commit_on_demand
    // and mi_option_arena_max_object_size (in KiB).
    const PAGE_COMMIT_ON_DEMAND: c_int = 40;
    const ARENA_MAX_OBJECT_SIZE: c_int = 45;
    // SAFETY: the global allocator links these C functions. Only pass the
    // version-specific enum value to its matching release before workers start.
    unsafe {
        if mi_version() == 30302 {
            mi_option_set_default(PAGE_COMMIT_ON_DEMAND, 1);
            // Keep the allocator's 4 MiB pages out of the pool used by
            // temporary cover and library buffers. Reusing an already
            // committed region for a few long-lived objects can otherwise
            // pin the whole region after the burst ends.
            mi_option_set_default(ARENA_MAX_OBJECT_SIZE, 3968);
        }
    }
}
/// Flush only unused mimalloc pages at the end of a burst. Never touch
/// live allocations, the OS working set, or the audio callbacks.
pub(crate) fn release_idle_pages() {
    unsafe extern "C" {
        fn mi_collect(force: bool);
    }
    // SAFETY: exported by the linked global allocator. Collect the calling
    // thread's free lists, with no borrowed blocks passed to the allocator.
    unsafe { mi_collect(true) }
}

fn main() {
    configure_heap();
    match run() {
        Ok(code) => std::process::exit(code),
        Err(e) => {
            eprintln!("{e}");
            std::process::exit(if e.is::<PlaylistUsage>() { 2 } else { 1 })
        }
    }
}
