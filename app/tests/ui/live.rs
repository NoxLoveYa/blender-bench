//! What others do on disk shows by itself, and what the window asks before it touches their benchmarks.

use std::cell::RefCell;
use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use bench::{Case, Experiment, NewExperiment, Result, SkillCommit, Version};
use blender_bench::source::{Disk, Source};
use blender_bench::ui::{Benchmark, CardMenu, Home, Question, Screen};
use blender_bench::{App, Args};
use image::RgbaImage;
use nuk::testing;
use slint::platform::Key;
use slint::{ComponentHandle as _, Model as _};

use crate::support::{NOW, Opened, open_with};

/// A real store in a folder of its own. What runs is only told, not done.
struct Bench {
    disk: Disk,
    root: PathBuf,
    running: Mutex<Vec<String>>,
    stopped: Mutex<Vec<String>>,
    /// The experiments that were read.
    read: Mutex<Vec<String>>,
}

impl Bench {
    fn new(name: &str) -> Arc<Self> {
        let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("live-{name}"));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        Arc::new(Self {
            disk: Disk::at(&root),
            root,
            running: Mutex::default(),
            stopped: Mutex::default(),
            read: Mutex::default(),
        })
    }

    /// As another process does it: `experiment.json` comes last.
    fn add(&self, id: &str, title: &str, by: &str, age: u64, running: bool) {
        let folder = self.root.join("experiments").join(id);
        fs::create_dir_all(folder.join("case")).unwrap();
        fs::create_dir_all(folder.join("versions/opus")).unwrap();
        for run in ["opus-1", "opus-2"] {
            fs::create_dir_all(folder.join("runs").join(run)).unwrap();
        }
        fs::write(
            folder.join("case/case.json"),
            r#"{"title":"Crate","minutes":30,"views":[]}"#,
        )
        .unwrap();
        fs::write(
            folder.join("versions/opus/version.json"),
            r#"{"title":"Opus","model":"claude-opus-5-6","effort":"high","skills":"none"}"#,
        )
        .unwrap();
        let created = NOW - age;
        fs::write(
            folder.join("experiment.json"),
            format!(
                r#"{{"title":"{title}","by":"{by}","created":{created},"parallel":1,"case":"crate","versions":["opus"],"runs":["opus-1","opus-2"]}}"#
            ),
        )
        .unwrap();
        if running {
            self.running.lock().unwrap().push(id.into());
        }
    }

    fn write_outcome(&self, id: &str, run: &str, json: &str) {
        let folder = self
            .root
            .join("experiments")
            .join(id)
            .join("runs")
            .join(run);
        fs::write(folder.join("new"), json).unwrap();
        fs::rename(folder.join("new"), folder.join("outcome.json")).unwrap();
    }
}

impl Source for Bench {
    fn cases(&self) -> Result<Vec<Case>> {
        self.disk.cases()
    }
    fn cases_dir(&self) -> PathBuf {
        self.disk.cases_dir()
    }
    fn versions(&self) -> Result<Vec<Version>> {
        self.disk.versions()
    }
    fn save_version(&self, version: &Version) -> Result<()> {
        self.disk.save_version(version)
    }
    fn commits(&self) -> Result<Vec<SkillCommit>> {
        Ok(Vec::new())
    }
    fn ids(&self) -> Result<Vec<String>> {
        self.disk.ids()
    }
    fn mark(&self, id: &str) -> u64 {
        self.disk.mark(id)
    }
    fn experiment(&self, id: &str) -> Result<Experiment> {
        self.read.lock().unwrap().push(id.into());
        self.disk.experiment(id)
    }
    fn create(&self, new: &NewExperiment) -> Result<String> {
        self.disk.create(new)
    }
    fn start(&self, id: &str) -> Result<()> {
        self.running.lock().unwrap().push(id.into());
        Ok(())
    }
    fn stop(&self, id: &str) -> Result<()> {
        self.running.lock().unwrap().retain(|r| r != id);
        self.stopped.lock().unwrap().push(id.into());
        Ok(())
    }
    fn is_running(&self, id: &str) -> bool {
        self.running.lock().unwrap().iter().any(|r| r == id)
    }
    fn picture(&self, path: &Path, side: u32) -> Result<RgbaImage> {
        self.disk.picture(path, side)
    }
    fn open_folder(&self, folder: &Path) -> Result<()> {
        self.disk.open_folder(folder)
    }
}

/// The next look of the window.
fn a_second_later(opened: &Opened) {
    testing::advance(1000);
    opened.settle();
}

fn titles(opened: &Opened) -> Vec<String> {
    let rows = opened.window.global::<Home>().get_rows();
    rows.iter().map(|r| r.title.to_string()).collect()
}

#[test]
fn what_others_do_on_disk_appears_and_the_chosen_row_stays() {
    let bench = Bench::new("list");
    bench.add("old", "Old", "", 500, false);
    bench.add("mine", "Mine", "", 400, true);
    let opened = open_with(bench.clone(), 1280, 800);
    assert_eq!(titles(&opened), ["Mine", "Old"]);
    let home = opened.window.global::<Home>();
    // "Old" is the chosen row, and the menu of it is open.
    home.set_current(1);
    testing::right_click((500.0, 330.0));
    let menu = opened.window.global::<CardMenu>();
    assert_eq!((menu.get_group().as_str(), menu.get_index()), ("home", 1));

    bench.add("theirs", "Theirs", "blender-agent", 10, true);
    bench.write_outcome("mine", "opus-1", r#"{"state":"building","started":1}"#);
    bench.read.lock().unwrap().clear();
    a_second_later(&opened);
    assert_eq!(titles(&opened), ["Theirs", "Mine", "Old"]);
    assert_eq!((home.get_current(), menu.get_index()), (2, 2));
    let row = |i| home.get_rows().row_data(i).unwrap();
    assert_eq!(row(0).by, "by blender-agent");
    assert_eq!(row(1).state, "Running");
    // Only what changed was read, and then nothing.
    let mut read = std::mem::take(&mut *bench.read.lock().unwrap());
    read.sort();
    assert_eq!(read, ["mine", "theirs"]);
    a_second_later(&opened);
    assert!(bench.read.lock().unwrap().is_empty());

    // It ends, and another one is deleted.
    bench.running.lock().unwrap().clear();
    fs::remove_dir_all(bench.root.join("experiments/mine")).unwrap();
    a_second_later(&opened);
    assert_eq!(titles(&opened), ["Theirs", "Old"]);
    assert_eq!((home.get_current(), menu.get_index()), (1, 1));
}

#[test]
fn a_window_says_in_its_title_what_it_shows_and_opens_others() {
    let bench = Bench::new("titles");
    bench.add("a", "Do the skills help?", "", 100, false);
    let opened = open_with(bench, 1280, 800);
    let asked = Rc::new(RefCell::new(Vec::new()));
    let opener = asked.clone();
    opened.app.on_new_window(move |args: &Args| {
        opener.borrow_mut().push(args.clone());
        Ok(())
    });
    assert_eq!(opened.window.get_caption(), "Blender Bench");
    testing::press_with(Key::Control, "n");
    // One that is not there leaves the list open.
    opened.app.open_asked("b", Some(Screen::Compare));
    assert_eq!(opened.app.screen(), Screen::Home);
    opened.app.open_asked("a", None);
    opened.settle();
    assert_eq!(opened.app.screen(), Screen::Runs, "it has no results");
    assert_eq!(
        opened.window.get_caption(),
        "Do the skills help? - Blender Bench"
    );
    testing::press_with(Key::Control, "n");
    let list = Args {
        window: true,
        ..Args::default()
    };
    let same = Args {
        benchmark: Some("a".into()),
        screen: Some(Screen::Runs),
        ..list.clone()
    };
    assert_eq!(*asked.borrow(), [list, same]);
}

#[test]
fn stopping_the_benchmark_of_another_asks_and_names_them() {
    let bench = Bench::new("stop");
    bench.add("theirs", "Theirs", "blender-agent", 20, true);
    bench.add("mine", "Mine", "", 10, true);
    let opened = open_with(bench.clone(), 1280, 800);
    let question = opened.window.global::<Question>();
    opened.app.open("theirs");
    opened.settle();
    opened.window.global::<Benchmark>().invoke_stopped();
    assert!(question.get_open());
    assert!(question.get_text().contains("started by blender-agent"));
    // Nothing is built now, so nothing is lost.
    assert!(!question.get_text().contains("lost"));
    testing::press(Key::Escape);
    opened.settle();
    assert!(!question.get_open() && bench.stopped.lock().unwrap().is_empty());
    // One of the user with nothing at work just stops.
    opened.app.ask_to_stop("mine".into());
    opened.settle();
    assert!(!question.get_open());
    assert_eq!(*bench.stopped.lock().unwrap(), ["mine"]);

    bench.write_outcome("theirs", "opus-1", r#"{"state":"building","started":1}"#);
    a_second_later(&opened);
    opened.window.global::<Benchmark>().invoke_stopped();
    assert!(question.get_text().contains("lost"));
    question.invoke_answered(blender_bench::ui::Answer::Main);
    opened.settle();
    assert_eq!(*bench.stopped.lock().unwrap(), ["mine", "theirs"]);
    assert!(!opened.window.global::<Benchmark>().get_running());
}

#[test]
fn a_quit_leaves_benchmarks_running_unless_told_to_stop_them() {
    use blender_bench::ui::Answer;
    let bench = Bench::new("quit");
    let opened = open_with(bench.clone(), 1280, 800);
    let question = opened.window.global::<Question>();
    let quit = |app: &App| {
        app.quit(|_| ());
        opened.settle();
    };
    quit(&opened.app);
    assert!(!question.get_open(), "nothing runs");
    bench.add("theirs", "Theirs", "blender-agent", 20, true);
    bench.add("mine", "Mine", "", 10, true);
    for (answer, stopped) in [
        (Answer::Cancel, 0),
        // The first choice.
        (Answer::Main, 0),
        (Answer::Far, 2),
    ] {
        quit(&opened.app);
        assert!(question.get_open());
        assert_eq!(question.get_main(), "Quit, keep them running");
        assert!(
            question
                .get_text()
                .contains("1 of the 2 was started by blender-agent")
        );
        question.invoke_answered(answer);
        opened.settle();
        assert_eq!(bench.stopped.lock().unwrap().len(), stopped, "{answer:?}");
    }
}
