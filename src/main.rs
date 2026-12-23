#![recursion_limit = "512"]
// A window app on Windows: no console window opens beside it.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]
//! QStar — a fast, native code editor in Rust.

mod ai;
mod ai_inline;
mod assets;
mod browser;
mod carry;
mod multibuffer;
mod cli;
mod dap;
mod debug;
mod edit_ops;
mod compare;
mod editing;
mod emmet;
mod keybindings;
mod kits;
mod vim;
mod minimap;
mod notebook;
mod github;
mod java_debug;
mod office;
mod history;
mod i18n;
mod explorer;
mod ext;
#[cfg(test)]
mod fold_scan_tests;
#[cfg(test)]
mod typing_colors_tests;
#[cfg(all(test, unix))]
mod kits_real_tests;
mod find;
mod formatter;
mod git;
#[cfg_attr(target_os = "macos", allow(dead_code))]
mod instance;
mod http_client;
mod icons;
mod live_server;
mod launch;
mod recovery;
mod lsp;
mod opener;
mod package;
mod palette;
mod plugins;
mod project;
mod gallery;
mod remote;
mod devcontainer;
mod collab;
#[cfg(test)]
mod compat;
mod runner;
mod search;
mod settings;
mod settings_view;
mod snippets;
mod symbols;
mod sync;
mod update;
mod tasks;
mod ui;
mod unreal;
mod terminal;
mod term_links;
mod textfile;
mod testing;
mod themes;
mod tool_setup;
mod tour;
mod util;
mod viewer;
mod workspace;

use gpui_kit::component::{Theme, ThemeRegistry, TitleBar, TransparentRoot};
use gpui_kit::*;

use crate::settings::Settings;
use crate::workspace::Workspace;

pub const APP_NAME: &str = "QStar";

/// Accent swatches offered in Settings: (name, hex).
pub const ACCENTS: &[(&str, &str)] = &[
    ("Corona", "#f2b36d"),
    ("Nebula", "#b48cff"),
    ("Aurora", "#4fd8b8"),
    ("Comet", "#7c9cff"),
    ("Mars", "#ff6b6b"),
    ("Pulsar", "#ff7ac6"),
];

fn parse_hex(hex: &str) -> Option<Hsla> {
    let h = hex.trim().trim_start_matches('#');
    if h.len() != 6 {
        return None;
    }
    u32::from_str_radix(h, 16).ok().map(|v| rgb(v).into())
}

/// Apply the theme, accent and editor font from settings.
pub fn apply_theme(settings: &Settings, cx: &mut App) {
    themes::register_selected(settings, cx);
    let registry = ThemeRegistry::global(cx).themes();
    let config = registry
        .get(&SharedString::from(settings.theme.clone()))
        .or_else(|| registry.get(&SharedString::from("Orion")))
        .cloned();
    let accent = parse_hex(&settings.accent);
    let font: SharedString = settings.editor_font.clone().into();
    let ui_size = settings::ui_size(settings);
    Theme::update(cx, move |theme| {
        if let Some(config) = config {
            theme.apply_config(&config);
        }
        theme.mono_font_family = font;
        theme.font_size = px(ui_size);
        if let Some(a) = accent {
            let dark = theme.is_dark();
            let hover = if dark { a.blend(white().opacity(0.12)) } else { a.blend(black().opacity(0.08)) };
            theme.primary = a;
            theme.primary_hover = hover;
            theme.primary_active = a.blend(black().opacity(0.1));
            theme.button_primary = a;
            theme.button_primary_hover = hover;
            theme.button_primary_active = a.blend(black().opacity(0.1));
            theme.ring = a;
            theme.caret = a;
            theme.link = a;
            theme.link_hover = hover;
            theme.link_active = a;
            theme.list_active = a.opacity(0.16);
            theme.list_highlight_foreground = a;
            theme.selection = a.opacity(0.28);
            theme.sidebar_primary = a;
            theme.progress_bar = a;
            theme.slider_bar = a;
            theme.drag_border = a;
        }
    });
}

/// When `main()` started (for `qstar --bench`).
pub static STARTED: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();

/// `QSTAR_TRACE_STARTUP=1`: print the time (seconds since 1970) at each
/// step of starting, to find what makes a launch slow.
pub(crate) fn trace_startup(step: &str) {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if *ON.get_or_init(|| std::env::var_os("QSTAR_TRACE_STARTUP").is_some()) {
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
        eprintln!("{:.4} startup: {step}", now.as_secs_f64());
        if let Some(start) = STARTED.get() {
            log::info!("startup {step} {:.3} ms", start.elapsed().as_secs_f64() * 1000.);
        }
    }
}

/// Opt-in measurements, without file names or buffer contents.
pub(crate) fn demand_start() -> Option<std::time::Instant> {
    static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    ENABLED.get_or_init(|| std::env::var_os("QSTAR_TRACE_DEMAND").is_some()).then(std::time::Instant::now)
}

pub(crate) fn demand_elapsed(event: &'static str, start: std::time::Instant) {
    let elapsed = start.elapsed();
    log::info!("demand {event} {:.3} ms under_100={}", elapsed.as_secs_f64() * 1000., elapsed < std::time::Duration::from_millis(100));
}

fn main() {
    trace_startup("main");
    let _ = STARTED.set(std::time::Instant::now());
    // `QStar --version` (the `qstar -v` command and the updater ask).
    if std::env::args().nth(1).as_deref() == Some("--version") {
        println!("{}", env!("CARGO_PKG_VERSION"));
        return;
    }
    // Used when building the app bundle: the launcher shipped inside it.
    if std::env::args().any(|a| a == "--print-bundled-launcher") {
        use std::io::Write as _;
        let mut out = std::io::stdout().lock();
        if let Err(err) = out.write_all(cli::bundled_script().as_bytes()).and_then(|_| out.flush()) {
            eprintln!("qstar: {err}");
            std::process::exit(1);
        }
        return;
    }
    // `qstar --install-shell-command`: install the terminal launcher and exit
    // (also used by scripted installs).
    if std::env::args().any(|a| a == "--install-shell-command") {
        match cli::install() {
            Ok(path) => {
                println!("Installed {}", path.display());
                return;
            }
            Err(err) => {
                eprintln!("qstar: {err}");
                std::process::exit(1);
            }
        }
    }

    // Windows and Linux start a new QStar for each opened file: hand the
    // paths to the one already running (before touching its log) and stop
    // here.
    #[cfg(not(target_os = "macos"))]
    let (from_args, testing) = {
        let args: Vec<String> = std::env::args().skip(1).collect();
        let testing = args.iter().any(|a| a.starts_with("--selftest") || a == "--bench-tabs" || a == "--bench" || a == "--screenshots");
        let items = std::env::current_dir().map(|cwd| instance::items_from_args(&args, &cwd)).unwrap_or_default();
        if !testing && instance::forward(&Settings::dir(), &items) {
            return;
        }
        (items, testing)
    };

    // Log to a file as well: a Finder-launched app has nowhere to print.
    let mut logger = env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info"));
    let _ = std::fs::create_dir_all(Settings::dir());
    if let Ok(file) = std::fs::File::create(Settings::dir().join("qstar.log")) {
        logger.target(env_logger::Target::Pipe(Box::new(file)));
    }
    logger.init();

    // Overlap settings I/O with platform, font and GPUI initialisation.
    // Join before applying any settings so the first frame uses the right
    // palette, type size, locale and user preferences.
    // Load the tab/window manifest on the same worker. Neither file depends
    // on the graphics context, and keeping one worker bounds startup I/O.
    let read_profile = || (Settings::load(), settings::Session::load());
    let preferences = std::thread::Builder::new().name("settings".into()).spawn(read_profile);

    // Files macOS asks us to open (Finder, Dock, `open -a`) arrive here,
    // possibly before the window exists; they're queued and delivered.
    let incoming = opener::Incoming::default();
    let (wake_tx, wake_rx) = smol::channel::unbounded::<()>();
    #[cfg(not(target_os = "macos"))]
    {
        if let Ok(mut q) = incoming.0.lock() {
            q.extend(from_args);
        }
        if !testing {
            let wake = wake_tx.clone();
            if let Err(error) = instance::listen(&Settings::dir(), incoming.clone(), move || {
                let _ = wake.try_send(());
            }) {
                log::warn!("instance handoff unavailable: {error}");
            }
        }
    }
    #[cfg(windows)]
    update::remove_replaced();
    // Linux: X11 (natively, or XWayland in a Wayland session), which the
    // built-in browser and previews need: WebKitGTK is embedded as an X11
    // child window.
    #[cfg(target_os = "linux")]
    let app = gpui_kit::platform::linux(gpui_kit::WindowingModes::X11).with_assets(assets::Assets);
    #[cfg(not(target_os = "linux"))]
    let app = gpui_kit::application().with_assets(assets::Assets);
    {
        let incoming = incoming.clone();
        app.on_open_urls(move |urls| {
            if let Ok(mut q) = incoming.0.lock() {
                q.extend(opener::items_from_urls(&urls));
            }
            let _ = wake_tx.try_send(());
        });
    }
    // Clicking the Dock icon with every window closed opens a fresh one.
    app.on_reopen(|cx| {
        if opener::Windows::count(cx) == 0 {
            open_workspace_window(workspace::Start::Empty, cx);
        } else {
            opener::deliver(cx);
        }
    });
    trace_startup("app created");
    app.run(move |cx| {
            trace_startup("app running");
            gpui_kit::init(cx);
            trace_startup("gpui-kit ready");
            #[cfg(target_os = "macos")]
            set_dock_icon_if_unbundled();
            cx.set_global(incoming.clone());
            cx.spawn(async move |cx| {
                while wake_rx.recv().await.is_ok() {
                    let _ = cx.update(|cx| {
                        // Started again with nothing to open: come to the front.
                        if !util::MAC && cx.try_global::<opener::Incoming>().is_some_and(|q| q.is_empty()) {
                            opener::bring_to_front(cx);
                        }
                        opener::deliver(cx)
                    });
                }
            })
            .detach();

            if let Err(err) = cx.text_system().add_fonts(assets::font_bytes()) {
                log::warn!("failed to load bundled fonts: {err}");
            }

            trace_startup("fonts added");
            let (settings, session) = match preferences {
                Ok(worker) => worker.join().unwrap_or_else(|error| std::panic::resume_unwind(error)),
                Err(_) => read_profile(),
            };
            if !cx.has_global::<settings::SharedSession>() {
                cx.set_global(settings::SharedSession(std::rc::Rc::new(std::cell::RefCell::new(session))));
            }
            trace_startup("settings loaded");
            apply_theme(&settings, cx);
            trace_startup("settings and theme");
            i18n::set(&settings.language);
            cx.set_global(settings);
            // A new interface language redraws the menus and every window.
            let mut language = Settings::get(cx).language.clone();
            cx.observe_global::<Settings>(move |cx| {
                let now = &Settings::get(cx).language;
                if *now != language {
                    language = now.clone();
                    i18n::set(&language);
                    workspace::set_menus(cx);
                    cx.refresh_windows();
                }
            })
            .detach();
            sync::start(cx);
            update::start(cx);
            cx.on_action(|_: &workspace::CheckForUpdates, cx| cx.defer(|cx| update::check(cx, true)));
            // The workspace paints its own (possibly translucent) backdrop.
            cx.set_global(TransparentRoot(true));

            workspace::bind_keys(cx);
            workspace::set_menus(cx);
            cx.on_window_closed(|cx, _| {
                if cx.windows().is_empty() {
                    cx.set_global(opener::Quitting);
                    cx.quit();
                } else {
                    cx.defer(opener::Windows::save_layout);
                }
            })
            .detach();
            cx.on_action(|_: &workspace::NewWindow, cx| {
                open_workspace_window(workspace::Start::Empty, cx);
            });
            cx.on_action(|_: &workspace::Quit, cx| {
                // ⌘Q is handled inside the front window's update; act once
                // that's over, so the front window is included. Unsaved
                // changes are asked about first.
                cx.defer(workspace::request_quit);
            });
            // Quitting from the Dock or at logout: keep the windows as they are.
            cx.on_app_quit(|cx| {
                cx.set_global(opener::Quitting);
                async {}
            })
            .detach();
            trace_startup("keys and menus");
            crate::util::activate_app(cx);
            restore_windows(cx);
            trace_startup("windows opened");
            if std::env::args().any(|a| a == "--selftest-restore") {
                selftest_restore(cx);
            }
        });
}

/// Quit now: remember the windows, end debug sessions (the quit hooks don't
/// run for a quit that starts inside the app) and exit. Call it outside any
/// window update.
pub(crate) fn quit_now(cx: &mut App) {
    opener::Windows::save_layout(cx);
    cx.set_global(opener::Quitting);
    for (_, ws) in opener::Windows::all(cx) {
        if let Some(ws) = ws.upgrade() {
            ws.update(cx, |ws, _| ws.end_debugging());
        }
    }
    cx.quit();
}

/// The name of QStar's launcher on Linux (`dev.qstar.app.desktop`), the
/// same as the Mac's bundle ID.
#[cfg(target_os = "linux")]
pub const LINUX_APP_ID: &str = "dev.qstar.app";

/// QStar's icon for X11 windows, decoded once. 128 px is plenty for panels
/// and Alt+Tab; the launcher's own icon is the full-size one.
#[cfg(target_os = "linux")]
fn linux_window_icon() -> Option<std::sync::Arc<image::RgbaImage>> {
    static ICON: std::sync::OnceLock<Option<std::sync::Arc<image::RgbaImage>>> = std::sync::OnceLock::new();
    ICON.get_or_init(|| {
        let png = image::load_from_memory_with_format(include_bytes!("../assets/icon.png"), image::ImageFormat::Png)
            .map_err(|e| log::warn!("window icon: {e}"))
            .ok()?;
        Some(std::sync::Arc::new(image::imageops::resize(&png.to_rgba8(), 128, 128, image::imageops::FilterType::Lanczos3)))
    })
    .clone()
}

/// A bare binary (`cargo run`, the self-tests) isn't inside QStar.app, so
/// macOS would show a generic executable icon in the Dock. Set ours.
#[cfg(target_os = "macos")]
fn set_dock_icon_if_unbundled() {
    use objc2::{AllocAnyThread as _, MainThreadMarker};
    use objc2_app_kit::{NSApplication, NSImage};
    use objc2_foundation::NSData;
    let bundled = std::env::current_exe()
        .ok()
        .is_some_and(|exe| exe.ancestors().any(|p| p.extension().is_some_and(|e| e == "app")));
    if bundled {
        return;
    }
    let Some(mtm) = MainThreadMarker::new() else { return };
    let data = NSData::with_bytes(include_bytes!("../assets/icon.png"));
    let Some(image) = NSImage::initWithData(NSImage::alloc(), &data) else { return };
    let app = NSApplication::sharedApplication(mtm);
    unsafe { app.setApplicationIconImage(Some(&image)) };
    log::info!("dock icon set (running outside QStar.app)");
}

/// Reopen the windows from last time (front window last, so it ends up in
/// front), or one window when there's nothing to restore.
fn restore_windows(cx: &mut App) {
    let testing = std::env::args().any(|a| (a.starts_with("--selftest") && a != "--selftest-restore") || a == "--bench-tabs" || a == "--bench" || a == "--screenshots");
    let session = settings::SharedSession::get(cx);
    let (mut saved, last_folder) = {
        let s = session.borrow();
        (s.windows.iter().filter(|w| w.is_valid()).cloned().collect::<Vec<_>>(), s.last_folder.clone())
    };
    if testing {
        saved.clear();
    }
    let front = saved.pop();
    for w in saved {
        let bounds = w.window_bounds(cx);
        open_window_at(workspace::Start::Saved(w.folder), bounds, cx);
    }
    match front {
        Some(w) => {
            let bounds = w.window_bounds(cx);
            open_window_at(workspace::Start::Restore(w.folder), bounds, cx);
        }
        // First launch after an update: the last folder, as before.
        None => open_workspace_window(workspace::Start::Restore(last_folder), cx),
    }
}

/// Open a QStar window with its own workspace. New windows cascade from the
/// front one so they don't stack exactly on top of it.
pub fn open_workspace_window(start: workspace::Start, cx: &mut App) {
    open_window_at(start, None, cx);
}

fn open_window_at(start: workspace::Start, saved_bounds: Option<WindowBounds>, cx: &mut App) {
    let glass = Settings::get(cx).glass_on();
    let mut bounds = Bounds::centered(None, size(px(1440.), px(900.)), cx);
    if let Some((front, _)) = opener::Windows::front(cx)
        && let Ok(front_bounds) = front.update(cx, |_, window, _| window.bounds())
    {
        bounds = Bounds::new(front_bounds.origin + point(px(28.), px(28.)), front_bounds.size);
    }
    let mut options = WindowOptions {
        window_bounds: Some(saved_bounds.unwrap_or(WindowBounds::Windowed(bounds))),
        window_min_size: Some(size(px(720.), px(480.))),
        window_background: if glass {
            WindowBackgroundAppearance::Blurred
        } else {
            WindowBackgroundAppearance::Opaque
        },
        ..TitleBar::window_options()
    };
    if let Some(titlebar) = options.titlebar.as_mut() {
        titlebar.traffic_light_position = Some(point(px(16.), px(16.)));
    }
    // Linux: the app ID ties windows to QStar's launcher (its name, icon and
    // pinned panel button); X11 also takes the icon from the window.
    #[cfg(target_os = "linux")]
    {
        options.app_id = Some(LINUX_APP_ID.to_string());
        options.icon = linux_window_icon();
    }
    let opened = gpui_kit::open_window(options, cx, |window, cx| {
        trace_startup("window created");
        window.set_window_title(APP_NAME);
        let ws = cx.new(|cx| Workspace::new(start, window, cx));
        trace_startup("workspace created");
        let focus = ws.focus_handle(cx);
        window.defer(cx, move |window, cx| focus.focus(window, cx));
        ws
    });
    match opened {
        Ok((handle, ws)) => {
            opener::Windows::register(cx, handle, ws.downgrade());
            // The close button asks first when the window has unsaved files.
            let _ = handle.update(cx, |_, window, cx| {
                window.on_window_should_close(cx, move |_, cx| workspace::should_close(handle, cx));
            });
            crate::util::activate_app(cx);
            let _ = handle.update(cx, |_, window, _| window.activate_window());
            log::info!("window opened ({} open)", opener::Windows::count(cx));
            cx.defer(opener::Windows::save_layout);
        }
        Err(err) => log::error!("failed to open window: {err}"),
    }
}

/// `--selftest-restore`: check the windows from last time came back, close
/// one, quit, and leave the result in a report (the session is checked
/// after exit by the caller).
fn selftest_restore(cx: &mut App) {
    cx.spawn(async move |cx| {
        smol::Timer::after(std::time::Duration::from_secs(3)).await;
        let report = cx.update(|cx| {
            let windows = opener::Windows::all(cx);
            let mut lines = vec![format!("open {}", windows.len())];
            for (handle, ws) in &windows {
                let folder = ws.upgrade().and_then(|w| w.read(cx).folder(cx));
                let bounds = handle.update(cx, |_, window, _| window.window_bounds()).ok();
                lines.push(format!("window {:?} {:?}", folder, bounds.map(|b| b.get_bounds())));
            }
            lines.join("\n")
        });
        let _ = std::fs::write(std::env::temp_dir().join("qstar-restore-report.txt"), report);
        // Close the oldest window; the session should then list only the other.
        let keep = std::env::var("QSTAR_TEST_KEEP_WINDOWS").is_ok();
        let _ = cx.update(|cx| {
            if keep {
                return;
            }
            if let Some((handle, _)) = opener::Windows::all(cx).first().cloned() {
                let _ = handle.update(cx, |_, window, _| window.remove_window());
            }
        });
        smol::Timer::after(std::time::Duration::from_millis(800)).await;
        let _ = cx.update(|cx| cx.dispatch_action(&workspace::Quit));
    })
    .detach();
}
