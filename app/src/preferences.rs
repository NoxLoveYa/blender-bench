//! What all windows share, each in a small file: the theme, of which a change in one window reaches the others, and
//! what was chosen last.

use std::cell::RefCell;
use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use bench::{EFFORTS, Reviewer, reviewers};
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
        let text = theme.to_string();
        match write(file, &text) {
            Ok(()) => drop(self.seen.replace(text)),
            Err(e) => self.kit.error(&format!("The theme was not saved: {e}")),
        }
    }
}

fn write(file: &Path, text: &str) -> std::io::Result<()> {
    if let Some(folder) = file.parent() {
        fs::create_dir_all(folder)?;
    }
    fs::write(file, text)
}

/// Who reviews, and whether a new benchmark is reviewed by itself at all.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Reviewing {
    pub reviewer: Reviewer,
    pub off: bool,
}

/// The choice made last, in this window or another one.
#[derive(Default)]
pub struct LastReviewer {
    file: RefCell<Option<PathBuf>>,
    /// Without a file, or when it can't be written.
    here: RefCell<Reviewing>,
}

impl LastReviewer {
    /// Read when a screen or dialog with the choice opens: one that is open does not change under the user's hands.
    pub fn get(&self) -> Reviewing {
        let file = self.file.borrow();
        let text = file.as_ref().and_then(|f| fs::read_to_string(f).ok());
        if let Some(read) = text.and_then(|t| parse(&t)) {
            self.here.replace(read);
        }
        self.here.borrow().clone()
    }

    pub fn set(&self, reviewing: Reviewing) -> std::io::Result<()> {
        let Reviewer { model, effort } = &reviewing.reviewer;
        let off = if reviewing.off { " off" } else { "" };
        let text = format!("{model} {effort}{off}");
        self.here.replace(reviewing);
        let file = self.file.borrow();
        file.as_ref().map_or(Ok(()), |file| write(file, &text))
    }
}

/// Another choice made last, as one word: read and written as the reviewer.
#[derive(Default)]
pub struct Last {
    file: RefCell<Option<PathBuf>>,
    here: RefCell<String>,
}

impl Last {
    /// "" before the first choice.
    pub fn get(&self) -> String {
        let file = self.file.borrow();
        let text = file.as_ref().and_then(|f| fs::read_to_string(f).ok());
        if let Some(text) = text {
            self.here.replace(text.trim().to_owned());
        }
        self.here.borrow().clone()
    }

    pub fn set(&self, text: &str) -> std::io::Result<()> {
        self.here.replace(text.to_owned());
        let file = self.file.borrow();
        file.as_ref().map_or(Ok(()), |file| write(file, text))
    }
}

/// `None` for a file of another version of the app, which may offer others.
fn parse(text: &str) -> Option<Reviewing> {
    let mut words = text.split_whitespace();
    let (model, effort, off) = (words.next()?, words.next()?, words.next());
    let is_offered = reviewers().iter().any(|r| r.reviewer.model == model);
    (is_offered && EFFORTS.contains(&effort)).then(|| Reviewing {
        reviewer: Reviewer {
            model: model.into(),
            effort: effort.into(),
        },
        off: off == Some("off"),
    })
}

/// Reads the theme now and each second. Without a file it is that of the system until it is picked. `folder` is where
/// all windows keep them.
pub fn connect(app: &App, window: &MainWindow, folder: Option<PathBuf>) {
    let file = |name: &str| folder.as_ref().map(|f| f.join(name));
    app.last_reviewer().file.replace(file("reviewer.txt"));
    app.last_first().file.replace(file("ranking.txt"));
    app.last_quality().file.replace(file("quality.txt"));
    let theme = Rc::new(Theme {
        kit: app.kit().clone(),
        window: window.as_weak(),
        file: file("theme.txt"),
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_choice_reaches_the_next_window_and_a_strange_file_is_left_alone() {
        let folder = std::env::temp_dir().join(format!("bench-reviewer-{}", std::process::id()));
        let file = folder.join("reviewer.txt");
        let window = || LastReviewer {
            file: RefCell::new(Some(file.clone())),
            ..LastReviewer::default()
        };
        assert_eq!(window().get(), Reviewing::default());
        let chosen = Reviewing {
            reviewer: Reviewer {
                model: "claude-opus-5-6".into(),
                effort: "max".into(),
            },
            off: true,
        };
        window().set(chosen.clone()).unwrap();
        assert_eq!(window().get(), chosen);
        for strange in ["", "claude-opus-5-6", "gpt high", "claude-opus-5-6 huge"] {
            fs::write(&file, strange).unwrap();
            assert_eq!(window().get(), Reviewing::default(), "{strange}");
        }
        fs::remove_dir_all(folder).unwrap();
    }
}
