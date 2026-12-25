//! The conversion of a `.blend` of a build at work. This program is also the stand-in for Blender: the file that it is
//! to convert says what it does. Each test has its own work folders, its own copies and its own notes of the stand-in.

use std::env;
use std::fs::{self, File};
use std::io::Write as _;
use std::os::windows::fs::OpenOptionsExt as _;
use std::path::{Path, PathBuf};
use std::process;
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use bench::{Converter, Pace, Snapshots, Want};

/// Far longer than anything here takes: only a hang reaches it.
const PATIENCE: Duration = Duration::from_secs(60);

fn main() {
    let args: Vec<String> = env::args().skip(1).collect();
    if args.first().is_some_and(|a| a == "-b") {
        return stand_in(&args);
    }
    let tests: [(&str, fn()); 5] = [
        (
            "a_copy_is_converted_and_the_work_folder_stays_free",
            a_copy_is_converted_and_the_work_folder_stays_free,
        ),
        (
            "a_failed_or_endless_conversion_is_not_tried_again",
            a_failed_or_endless_conversion_is_not_tried_again,
        ),
        (
            "what_is_no_longer_wanted_ends_and_leaves_nothing",
            what_is_no_longer_wanted_ends_and_leaves_nothing,
        ),
        ("one_at_a_time", one_at_a_time),
        (
            "closing_does_not_wait_for_a_copy",
            closing_does_not_wait_for_a_copy,
        ),
    ];
    let words: Vec<_> = args.iter().filter(|a| !a.starts_with('-')).collect();
    for (name, test) in tests {
        if words.is_empty() || words.iter().any(|w| name.contains(w.as_str())) {
            test();
            println!("test {name} ... ok");
        }
    }
}

/// A whole GLB that holds `content`.
fn glb(content: &str) -> Vec<u8> {
    let length = (12 + content.len() as u32).to_le_bytes();
    [b"glTF\x02\0\0\0", &length[..], content.as_bytes()].concat()
}

/// `-b <flags> --python <script> -- <copy> <glb> <folder of the .blend> <work folder>`
fn stand_in(args: &[String]) {
    let files = &args[args.iter().position(|a| a == "--").unwrap() + 1..];
    let [copy, out, _, work] = files else {
        panic!("{files:?}")
    };
    let notes = Path::new(work).parent().unwrap().join("notes");
    // Held while this process lives.
    let running = File::options()
        .write(true)
        .create(true)
        .truncate(false)
        .share_mode(0)
        .open(notes.join("running"));
    if running.is_err() {
        fs::write(notes.join("two-at-once"), "").unwrap();
    }
    let flags = ["--factory-startup", "--disable-autoexec", "--offline-mode"];
    assert!(flags.iter().all(|f| args.iter().any(|a| a == f)));
    let text = fs::read_to_string(copy).unwrap();
    let (order, content) = text.split_once(' ').unwrap_or((&text, ""));
    let mut runs = File::options()
        .append(true)
        .create(true)
        .open(notes.join("runs"))
        .unwrap();
    writeln!(runs, "{order}|{copy}").unwrap();
    drop(runs);
    match order {
        "fail" => process::exit(1),
        "nothing" => return,
        "hang" => loop {
            thread::park();
        },
        "wait" => until(|| notes.join("go").exists()),
        // Long enough for a second one to be seen.
        "slow" => thread::sleep(Duration::from_millis(500)),
        _ => {}
    }
    fs::write(out, glb(content)).unwrap();
}

fn until(mut done: impl FnMut() -> bool) {
    let end = Instant::now() + PATIENCE;
    while !done() {
        assert!(Instant::now() < end, "it did not happen");
        thread::sleep(Duration::from_millis(20));
    }
}

struct Place {
    root: PathBuf,
}

impl Place {
    fn new(name: &str) -> Self {
        let root = env::temp_dir().join(format!("bench-convert-{name}-{}", process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("notes")).unwrap();
        Self { root }
    }

    fn converter(&self, limit: Duration) -> Converter {
        let snapshots = Snapshots::new(&self.root.join("copies")).unwrap();
        let pace = Pace {
            limit,
            interval: Duration::ZERO,
            gather: Duration::ZERO,
        };
        let converter = Converter::new(env::current_exe().unwrap(), Arc::new(snapshots), pace);
        converter.allow(true);
        converter
    }

    /// The `.blend` of the build `name`, which holds `order`.
    fn want(&self, name: &str, order: &str) -> Want {
        let folder = self.root.join(name);
        fs::create_dir_all(&folder).unwrap();
        let blend = folder.join("model.blend");
        fs::write(&blend, order).unwrap();
        let data = fs::metadata(&blend).unwrap();
        Want {
            folder,
            blend,
            stamp: (data.modified().unwrap(), data.len()),
            shown: None,
        }
    }

    /// The `.blend` in the room of a conversion, once it is there.
    fn copy(&self) -> Option<PathBuf> {
        let list = |folder: PathBuf| fs::read_dir(folder).into_iter().flatten().flatten();
        let apps = list(self.root.join("copies"));
        let rooms = apps.flat_map(|app| list(app.path()));
        let mut files = rooms.flat_map(|room| list(room.path())).map(|f| f.path());
        files.find(|file| file.extension().is_some_and(|e| e == "blend"))
    }

    /// What the stand-in was asked to do, and with which copy.
    fn runs(&self) -> Vec<(String, PathBuf)> {
        let text = fs::read_to_string(self.root.join("notes/runs")).unwrap_or_default();
        let lines = text.lines().filter_map(|line| line.split_once('|'));
        lines.map(|(a, b)| (a.into(), b.into())).collect()
    }

    fn is_running(&self) -> bool {
        let running = self.root.join("notes/running");
        running.exists() && File::open(running).is_err()
    }

    /// What lies in the folders of the apps: the rooms of conversions, as no copy of a model is made here.
    fn rooms(&self) -> usize {
        let apps = fs::read_dir(self.root.join("copies")).unwrap();
        let apps = apps.flatten().filter(|app| app.path().is_dir());
        apps.map(|app| fs::read_dir(app.path()).unwrap().count())
            .sum()
    }

    fn remove(self) {
        fs::remove_dir_all(self.root).unwrap();
    }
}

fn key(name: &str) -> (PathBuf, Option<u64>) {
    (name.into(), Some(1))
}

fn made(converter: &Converter, name: &str) -> (SystemTime, Vec<u8>) {
    let mut made = None;
    until(|| {
        made = converter.take(&key(name));
        made.is_some()
    });
    made.unwrap()
}

fn a_copy_is_converted_and_the_work_folder_stays_free() {
    let place = Place::new("copy");
    let converter = place.converter(PATIENCE);
    let want = place.want("opus", "wait first");
    converter.want(&key("opus"), Some(want.clone()), None);
    until(|| !place.runs().is_empty());
    // The build goes on to save and to delete, as it likes.
    let aside = want.folder.join("model.blend1");
    fs::rename(&want.blend, &aside).unwrap();
    fs::write(&want.blend, "wait second").unwrap();
    fs::remove_file(&want.blend).unwrap();
    fs::remove_file(&aside).unwrap();
    fs::write(place.root.join("notes/go"), "").unwrap();
    assert_eq!(made(&converter, "opus"), (want.stamp.0, glb("first")));
    assert_eq!(fs::read_dir(&want.folder).unwrap().count(), 0);
    // The copy was not in the work folder, and its name said nothing.
    let copy = place.runs()[0].1.clone();
    assert!(copy.starts_with(place.root.join("copies")));
    let stem = copy.file_stem().unwrap().to_str().unwrap();
    assert!(stem.len() == 16 && stem.bytes().all(|b| b.is_ascii_hexdigit()));
    until(|| place.rooms() == 0);
    converter.close();
    place.remove();
}

fn a_failed_or_endless_conversion_is_not_tried_again() {
    let place = Place::new("failed");
    let converter = place.converter(Duration::from_secs(3));
    for (number, order) in ["fail", "nothing", "hang"].into_iter().enumerate() {
        let want = place.want("opus", order);
        converter.want(&key("opus"), Some(want.clone()), None);
        until(|| place.runs().len() == 2 * number + 1);
        // Asked for again and again, and before another build, whose model is newer: that one is made all the same,
        // and it alone.
        let other = Want {
            shown: Some(SystemTime::now()),
            ..place.want("sonnet", &format!("glb after {order}"))
        };
        converter.want(&key("opus"), Some(want.clone()), None);
        converter.want(&key("sonnet"), Some(other), None);
        let after = glb(&format!("after {order}"));
        until(|| {
            converter.want(&key("opus"), Some(want.clone()), None);
            converter.take(&key("sonnet")).is_some_and(|m| m.1 == after)
        });
        assert_eq!(place.runs().len(), 2 * number + 2, "{order}");
        assert!(converter.take(&key("opus")).is_none());
    }
    // A file that has changed is another one.
    converter.want(&key("opus"), Some(place.want("opus", "glb mended")), None);
    assert_eq!(made(&converter, "opus").1, glb("mended"));
    converter.close();
    place.remove();
}

fn what_is_no_longer_wanted_ends_and_leaves_nothing() {
    let place = Place::new("ends");
    let converter = place.converter(PATIENCE);
    let want = place.want("opus", "hang");
    // The page is left, the build is over, it has exported a newer model.
    let ends: [fn(&Converter); 3] = [
        |c| c.allow(false),
        |c| c.keep(|_| false),
        |c| c.want(&key("opus"), None, Some(SystemTime::now())),
    ];
    for (number, end) in ends.into_iter().enumerate() {
        converter.allow(true);
        converter.want(&key("opus"), Some(want.clone()), None);
        until(|| place.runs().len() == number + 1);
        assert!(place.is_running());
        end(&converter);
        until(|| !place.is_running() && place.rooms() == 0);
        assert!(converter.take(&key("opus")).is_none());
    }
    // The app is closed: nothing is left when that has returned.
    converter.want(&key("opus"), Some(want), None);
    until(|| place.runs().len() == 4);
    converter.close();
    assert!(!place.is_running());
    assert_eq!(place.rooms(), 0);
    place.remove();
}

fn one_at_a_time() {
    let place = Place::new("one");
    // Two windows of the app, each with two builds.
    let windows = [place.converter(PATIENCE), place.converter(PATIENCE)];
    let builds = [["a", "b"], ["c", "d"]];
    for (window, names) in windows.iter().zip(builds) {
        for name in names {
            let want = place.want(name, &format!("slow {name}"));
            window.want(&key(name), Some(want), None);
        }
    }
    for (window, names) in windows.iter().zip(builds) {
        for name in names {
            assert_eq!(made(window, name).1, glb(name));
        }
    }
    assert_eq!(place.runs().len(), 4);
    assert!(!place.root.join("notes/two-at-once").exists());
    drop(windows);
    place.remove();
}

fn closing_does_not_wait_for_a_copy() {
    // As large as a `.blend` may be, so that it takes a while.
    const LENGTH: u64 = 256 << 20;
    let place = Place::new("closing");
    let converter = place.converter(PATIENCE);
    let want = place.want("opus", "glb large");
    let blend = File::options().write(true).open(&want.blend).unwrap();
    blend.set_len(LENGTH).unwrap();
    let data = blend.metadata().unwrap();
    drop(blend);
    let want = Want {
        stamp: (data.modified().unwrap(), data.len()),
        ..want
    };
    converter.want(&key("opus"), Some(want), None);
    // No sleep between the looks: the copy does not wait for the test. A second name of it shows how far it got once
    // its folder is gone.
    let seen = place.root.join("notes/copy");
    let end = Instant::now() + PATIENCE;
    while !place
        .copy()
        .is_some_and(|c| fs::hard_link(c, &seen).is_ok())
    {
        assert!(Instant::now() < end, "there is no copy");
        thread::yield_now();
    }
    converter.close();
    let copied = fs::metadata(&seen).unwrap().len();
    assert!(copied < LENGTH, "it was copied to its end");
    assert!(place.runs().is_empty());
    assert_eq!(place.rooms(), 0);
    place.remove();
}
