//! What the app is started with.

use crate::ui::Screen;

/// The autostart entry passes it, so that a login does not open the window.
pub const HIDDEN: &str = "--tray";
/// Invented data: nothing is built, and no benchmark is saved.
const DEMO: &str = "--demo";
/// An independent window in a process of its own.
const WINDOW: &str = "--window";
/// The one that window shows; `--screen` says how.
const BENCHMARK: &str = "--benchmark";
const SCREEN: &str = "--screen";
const SCREENS: [(&str, Screen); 5] = [
    ("compare", Screen::Compare),
    ("runs", Screen::Runs),
    ("ranking", Screen::Ranking),
    // The user's own.
    ("rank", Screen::Rank),
    // Its name before there were reviews; the averages are still there.
    ("averages", Screen::Ranking),
];

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Args {
    pub demo: bool,
    pub hidden: bool,
    pub window: bool,
    pub benchmark: Option<String>,
    /// `None`: its results, or its runs while there are none.
    pub screen: Option<Screen>,
}

impl Args {
    /// Without the name of the program. What it does not know is left out, and said in the second part.
    pub fn read(args: impl IntoIterator<Item = String>) -> (Self, Option<String>) {
        let mut read = Self::default();
        let mut trouble = None;
        let mut args = args.into_iter();
        while let Some(arg) = args.next() {
            match arg.as_str() {
                DEMO => read.demo = true,
                HIDDEN => read.hidden = true,
                WINDOW => read.window = true,
                // Both are about a window of its own.
                BENCHMARK => {
                    read.window = true;
                    read.benchmark = args.next();
                    if read.benchmark.is_none() {
                        trouble = Some(format!("{BENCHMARK} needs the id of a benchmark."));
                    }
                }
                SCREEN => {
                    read.window = true;
                    let name = args.next().unwrap_or_default();
                    let known = SCREENS.iter().find(|(known, _)| *known == name);
                    read.screen = known.map(|(_, screen)| *screen);
                    if known.is_none() {
                        trouble = Some(format!("{SCREEN} is compare, runs, ranking or rank."));
                    }
                }
                other => trouble = Some(format!("The app does not know \"{other}\".")),
            }
        }
        (read, trouble)
    }

    /// As `read` takes them.
    pub fn write(&self) -> Vec<String> {
        let mut args = Vec::new();
        for (is_set, arg) in [
            (self.demo, DEMO),
            (self.hidden, HIDDEN),
            (self.window, WINDOW),
        ] {
            if is_set {
                args.push(arg.to_owned());
            }
        }
        if let Some(id) = &self.benchmark {
            args.extend([BENCHMARK.to_owned(), id.clone()]);
        }
        if let Some((name, _)) = SCREENS.iter().find(|(_, s)| Some(*s) == self.screen) {
            args.extend([SCREEN.to_owned(), (*name).to_owned()]);
        }
        args
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(line: &str) -> (Args, Option<String>) {
        Args::read(line.split_whitespace().map(String::from))
    }

    #[test]
    fn a_window_of_its_own_is_asked_for_by_arguments() {
        assert_eq!(read(""), (Args::default(), None));
        let (args, trouble) = read("--window --benchmark 3-crate --screen averages --demo");
        let asked = Args {
            demo: true,
            window: true,
            benchmark: Some("3-crate".into()),
            screen: Some(Screen::Ranking),
            ..Args::default()
        };
        assert_eq!((&args, trouble), (&asked, None));
        // What one window passes on, the next one understands.
        assert_eq!(Args::read(args.write()), (asked, None));
        assert!(read("--benchmark x").0.window);
        assert_eq!(read("--screen rank").0.screen, Some(Screen::Rank));
        for bad in [
            "--window --benchmark",
            "--window --screen front",
            "--windows",
        ] {
            let (args, trouble) = read(bad);
            assert!(trouble.is_some(), "{bad}");
            assert_eq!((args.benchmark, args.screen), (None, None), "{bad}");
        }
    }
}
