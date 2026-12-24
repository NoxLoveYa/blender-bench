//! The theme, kept in a file that all windows share: a change in one reaches the others.

use std::cell::RefCell;
use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use slint::{ComponentHandle as _, Timer, TimerMode};

use crate::App;
use crate::ui::{MainWindow, Preferences};

struct Theme {
    kit: nuk::Kit,
    window: slint::Weak<MainWindow>,
    file: Option<PathBuf>,
    /// What the file said last. Only another text counts: one that could not be written does not take a choice back.
    seen: RefCell<String>,
}

impl Theme {
    fn set(&self, theme: i32) {
        self.kit.set_theme(match theme {
            1 => nuk::Theme::Light,
            2 => nuk::Theme::Dark,
            _ => nuk::Theme::System,
        });
        if let Some(window) = self.window.upgrade() {
            window.global::<Preferences>().set_theme(theme);
        }
    }

    fn read(&self) {
        let text = self.file.as_ref().and_then(|f| fs::read_to_string(f).ok());
        // Empty while another window writes it.
        let Some(text) = text.filter(|text| *text != *self.seen.borrow()) else {
            return;
        };
        if let Ok(theme) = text.trim().parse() {
            self.set(theme);
            self.seen.replace(text);
        }
    }

    fn pick(&self, theme: i32) {
        self.set(theme);
        let Some(file) = &self.file else { return };
        match write(file, theme) {
            Ok(text) => drop(self.seen.replace(text)),
            Err(e) => self.kit.error(&format!("The theme was not saved: {e}")),
        }
    }
}

fn write(file: &Path, theme: i32) -> std::io::Result<String> {
    if let Some(folder) = file.parent() {
        fs::create_dir_all(folder)?;
    }
    let text = theme.to_string();
    fs::write(file, &text)?;
    Ok(text)
}

/// Reads the theme now and each second. Without a file it is that of the system until it is picked.
pub fn connect(app: &App, window: &MainWindow, file: Option<PathBuf>) {
    let theme = Rc::new(Theme {
        kit: app.kit().clone(),
        window: window.as_weak(),
        file,
        seen: RefCell::default(),
    });
    theme.set(0);
    theme.read();
    let timer = Timer::default();
    let this = theme.clone();
    // One small file on the disk of the user: not worth another thread.
    timer.start(TimerMode::Repeated, Duration::from_secs(1), move || {
        this.read();
    });
    window
        .global::<Preferences>()
        .on_theme_picked(move |picked| {
            // It lives as long as the window.
            let _ = &timer;
            theme.pick(picked);
        });
}
