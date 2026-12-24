//! The smallest app of the kit: a window with settings, a tray icon, one instance. Copy this folder to start an app.

// No console window behind the app in release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use nuk_desktop::{
    autostart::Autostart,
    single_instance::{self, Instance},
    tray::{Entry, IconImage, Tray, TrayEvent, TrayHandle, TrayModel},
};
use slint::{ComponentHandle, Image, Rgba8Pixel, SharedPixelBuffer};

slint::include_modules!();
nuk::glue!(MainWindow);

/// What people read.
const NAME: &str = "My app";
/// What Windows knows the app by: for one instance, and for the autostart entry. No backslash.
const ID: &str = "my-app";
/// The autostart entry passes it, so that a login does not open the window.
const HIDDEN: &str = "--tray";

fn main() -> Result<(), Box<dyn std::error::Error>> {
    nuk::install_backend();
    let window = MainWindow::new()?;
    let weak = window.as_weak();
    let Instance::First(instance) = single_instance::acquire_with_signal(ID, move || {
        let _ = weak.upgrade_in_event_loop(|window| show(&window));
    })?
    else {
        return Ok(()); // The running one comes to the front.
    };
    let kit = nuk::attach(&window);
    let icon = icon();
    window.set_name(NAME.into());
    window.set_app_icon(Image::from_rgba8(icon.clone()));

    // The settings are not saved: an app that keeps them reads them here and writes them in these two handlers.
    let themed = kit.clone();
    window.on_theme_picked(move |theme| {
        themed.set_theme(match theme {
            1 => nuk::Theme::Light,
            2 => nuk::Theme::Dark,
            _ => nuk::Theme::System,
        });
    });
    // This one Windows keeps.
    let autostart = Autostart::new(ID, &std::env::current_exe()?, &[HIDDEN])?;
    window.set_autostart(autostart.refresh().unwrap_or(false));
    let weak = window.as_weak();
    window.on_autostart_toggled(move |on| {
        if let Err(e) = autostart.set_enabled(on) {
            kit.error(&format!("Windows did not take the change: {e}"));
        }
        if let Some(window) = weak.upgrade() {
            window.set_autostart(autostart.is_enabled().unwrap_or(false));
        }
    });

    let handle = TrayHandle::new();
    handle.set(TrayModel {
        tooltip: NAME.into(),
        menu: vec![
            command("open", "Open"),
            Entry::Separator,
            command("quit", "Quit"),
        ],
    });
    let image = IconImage::Rgba {
        data: icon.as_bytes().to_vec(),
        width: icon.width(),
        height: icon.height(),
    };
    let weak = window.as_weak();
    let _tray = Tray::new(&handle, image, move |event| {
        if event == TrayEvent::Chosen("quit".into()) {
            let _ = slint::quit_event_loop();
        } else {
            let _ = weak.upgrade_in_event_loop(|window| show(&window));
        }
    })?;

    if !std::env::args().any(|arg| arg == HIDDEN) {
        window.show()?;
    }
    // Closing the window only hides it: the app stays in the tray until "Quit".
    slint::run_event_loop_until_quit()?;
    // First, so that a launch from now on starts anew instead of calling an app that is going.
    drop(instance);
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

/// A grey dot for the window and the tray; an app with artwork of its own puts it here.
fn icon() -> SharedPixelBuffer<Rgba8Pixel> {
    let mut icon = SharedPixelBuffer::new(32, 32);
    for (i, pixel) in icon.make_mut_slice().iter_mut().enumerate() {
        let (x, y) = ((i % 32) as f32 - 15.5, (i / 32) as f32 - 15.5);
        let cover = (15.5 - x.hypot(y)).clamp(0.0, 1.0);
        *pixel = Rgba8Pixel::new(138, 131, 121, (cover * 255.0) as u8);
    }
    icon
}
