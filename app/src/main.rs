//! Blender Bench: the window, a tray icon, one instance.

// No console window behind the app in release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use blender_bench::source::{Demo, Disk, Source};
use blender_bench::ui::{MainWindow, Preferences};
use blender_bench::{App, icon};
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
/// The autostart entry passes it, so that a login does not open the window.
const HIDDEN: &str = "--tray";
/// Invented data: nothing is built and nothing is saved.
const DEMO: &str = "--demo";

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let has = |arg: &str| std::env::args().any(|a| a == arg);
    let demo = has(DEMO);
    // The demo runs beside the real one.
    let id = if demo { "blender-bench-demo" } else { ID };

    nuk::install_backend();
    let window = MainWindow::new()?;
    let weak = window.as_weak();
    let Instance::First(instance) = single_instance::acquire_with_signal(id, move || {
        let _ = weak.upgrade_in_event_loop(|window| show(&window));
    })?
    else {
        return Ok(()); // The running one comes to the front.
    };
    let source: Arc<dyn Source> = if demo {
        Arc::new(Demo::new(now()))
    } else {
        Arc::new(Disk::open())
    };
    let app = App::new(&window, source, now);
    window.set_name(NAME.into());
    window.set_app_icon(image(256));
    connect_preferences(&app, &window, demo)?;

    let handle = TrayHandle::new();
    handle.set(TrayModel {
        tooltip: NAME.into(),
        menu: vec![
            command("open", "Open"),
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
        let quits = event == TrayEvent::Chosen("quit".into());
        let _ = weak.upgrade_in_event_loop(move |window| {
            // The question of a quit needs the window too.
            if !quits || App::is_busy() {
                show(&window);
            }
            if quits {
                App::quit_current();
            }
        });
    })?;

    if !has(HIDDEN) {
        window.show()?;
    }
    // Closing the window only hides it, and the benchmarks go on: the app stays in the tray until "Quit".
    slint::run_event_loop_until_quit()?;
    // First, so that a launch from now on starts anew instead of calling an app that is going.
    drop(instance);
    Ok(())
}

/// Unix seconds.
fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// The theme is kept in a file of this name; Windows keeps the autostart.
fn theme_file() -> Option<PathBuf> {
    Some(
        PathBuf::from(std::env::var_os("LOCALAPPDATA")?)
            .join(ID)
            .join("theme.txt"),
    )
}

fn connect_preferences(
    app: &App,
    window: &MainWindow,
    demo: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    let preferences = window.global::<Preferences>();
    let file = theme_file().filter(|_| !demo);
    let set_theme = {
        let (kit, weak) = (app.kit().clone(), window.as_weak());
        move |theme: i32| {
            kit.set_theme(match theme {
                1 => nuk::Theme::Light,
                2 => nuk::Theme::Dark,
                _ => nuk::Theme::System,
            });
            if let Some(window) = weak.upgrade() {
                window.global::<Preferences>().set_theme(theme);
            }
        }
    };
    let kept = file.as_ref().and_then(|file| fs::read_to_string(file).ok());
    set_theme(kept.and_then(|text| text.trim().parse().ok()).unwrap_or(0));
    let kit = app.kit().clone();
    preferences.on_theme_picked(move |theme| {
        set_theme(theme);
        if let Some(file) = &file {
            let folder = file.parent().map_or(Ok(()), fs::create_dir_all);
            if let Err(e) = folder.and_then(|()| fs::write(file, theme.to_string())) {
                kit.error(&format!("The theme was not saved: {e}"));
            }
        }
    });

    let autostart = Autostart::new(ID, &std::env::current_exe()?, &[HIDDEN])?;
    preferences.set_autostart(
        if demo {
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
