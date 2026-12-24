//! Blender Bench: the main app with its tray icon, of which there is one, or a window of its own (`--window`).

// No console window behind the app in release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use blender_bench::source::{Demo, Disk, Source};
use blender_bench::ui::{MainWindow, Preferences};
use blender_bench::{App, Args, HIDDEN, icon, preferences};
use nuk_desktop::{
    autostart::Autostart,
    single_instance::{self, Instance},
    tray::{Entry, IconImage, Tray, TrayEvent, TrayHandle, TrayModel},
};
use slint::{ComponentHandle, Image, Rgba8Pixel, SharedPixelBuffer};

/// What people read.
const NAME: &str = "Blender Bench";
/// What Windows knows the app by: for one instance, and for the autostart entry.
const ID: &str = "blender-bench";
/// The demo runs beside the real one.
const DEMO_ID: &str = "blender-bench-demo";

fn main() -> Result<(), Box<dyn std::error::Error>> {
    // A benchmark at work is this same program, without a window.
    if bench::is_worker() {
        return Ok(());
    }
    let (args, trouble) = Args::read(std::env::args().skip(1));
    nuk::install_backend();
    let window = MainWindow::new()?;
    if args.window {
        let app = open(&window, &args, trouble)?;
        if let Some(id) = &args.benchmark {
            app.open_asked(id, args.screen);
        }
        // Until it is closed.
        window.run()?;
        app.finish();
        return Ok(());
    }
    run_main_app(&window, &args, trouble)
}

/// The window with its data, not shown yet.
fn open(
    window: &MainWindow,
    args: &Args,
    trouble: Option<String>,
) -> Result<App, Box<dyn std::error::Error>> {
    let source: Arc<dyn Source> = if args.demo {
        Arc::new(Demo::new(now()))
    } else {
        Arc::new(Disk::open())
    };
    let app = App::new(window, source, now);
    window.set_name(NAME.into());
    window.set_app_icon(image(256));
    preferences::connect(&app, window, theme_file(args.demo));
    connect_autostart(&app, window, args)?;
    let demo = args.demo;
    app.on_new_window(move |args| {
        let mut command = Command::new(std::env::current_exe().map_err(|e| e.to_string())?);
        let args = Args {
            demo,
            ..args.clone()
        };
        command.args(args.write());
        // Of its own: it outlives this one, and keeps none of its pipes open.
        for stream in [Command::stdin, Command::stdout, Command::stderr] {
            stream(&mut command, Stdio::null());
        }
        command.spawn().map(drop).map_err(|e| e.to_string())
    });
    if let Some(trouble) = trouble {
        app.kit().error(&trouble);
    }
    Ok(app)
}

fn run_main_app(
    window: &MainWindow,
    args: &Args,
    trouble: Option<String>,
) -> Result<(), Box<dyn std::error::Error>> {
    let weak = window.as_weak();
    let id = if args.demo { DEMO_ID } else { ID };
    let Instance::First(instance) = single_instance::acquire_with_signal(id, move || {
        let _ = weak.upgrade_in_event_loop(|window| show(&window));
    })?
    else {
        return Ok(()); // The running one comes to the front.
    };
    let app = open(window, args, trouble)?;

    let handle = TrayHandle::new();
    handle.set(TrayModel {
        tooltip: NAME.into(),
        menu: vec![
            command("open", "Open"),
            command("window", "New window"),
            Entry::Separator,
            command("quit", "Quit"),
        ],
    });
    let small = icon(32);
    let picture = IconImage::Rgba {
        width: small.width(),
        height: small.height(),
        data: small.into_raw(),
    };
    let weak = window.as_weak();
    let _tray = Tray::new(&handle, picture, move |event| {
        let _ = weak.upgrade_in_event_loop(move |window| {
            let Some(app) = App::current() else { return };
            match event {
                TrayEvent::Chosen(id) if id == "window" => app.open_window(None, None),
                // The question of a quit needs the window.
                TrayEvent::Chosen(id) if id == "quit" => app.quit(show),
                _ => show(&window),
            }
        });
    })?;

    if !args.hidden {
        window.show()?;
    }
    // Closing the window only hides it: the app stays in the tray until "Quit".
    slint::run_event_loop_until_quit()?;
    // First, so that a launch from now on starts anew instead of calling an app that is going.
    drop(instance);
    app.finish();
    Ok(())
}

/// Unix seconds.
fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// The demo has a theme of its own, so that its windows share one too.
fn theme_file(demo: bool) -> Option<PathBuf> {
    let folder = if demo { DEMO_ID } else { ID };
    Some(
        PathBuf::from(std::env::var_os("LOCALAPPDATA")?)
            .join(folder)
            .join("theme.txt"),
    )
}

/// Windows keeps it.
fn connect_autostart(
    app: &App,
    window: &MainWindow,
    args: &Args,
) -> Result<(), Box<dyn std::error::Error>> {
    let preferences = window.global::<Preferences>();
    let autostart = Autostart::new(ID, &std::env::current_exe()?, &[HIDDEN])?;
    preferences.set_autostart(
        if args.demo || args.window {
            autostart.is_enabled()
        } else {
            autostart.refresh()
        }
        .unwrap_or(false),
    );
    let (kit, weak) = (app.kit().clone(), window.as_weak());
    preferences.on_autostart_toggled(move |on| {
        if let Err(e) = autostart.set_enabled(on) {
            kit.error(&format!("Windows did not take the change: {e}"));
        }
        if let Some(window) = weak.upgrade() {
            window
                .global::<Preferences>()
                .set_autostart(autostart.is_enabled().unwrap_or(false));
        }
    });
    Ok(())
}

/// Brings the window up, out of the tray or from behind other windows.
fn show(window: &MainWindow) {
    if let Err(e) = window.show() {
        eprintln!("the window did not open: {e}");
    }
    nuk_desktop::window::focus_process_window(std::process::id());
}

fn command(id: &str, text: &str) -> Entry {
    Entry::Command {
        id: id.into(),
        text: text.into(),
        enabled: true,
    }
}

fn image(side: u32) -> Image {
    let icon = icon(side);
    Image::from_rgba8(SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(
        icon.as_raw(),
        side,
        side,
    ))
}
