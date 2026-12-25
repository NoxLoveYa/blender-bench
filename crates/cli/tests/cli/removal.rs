//! A removed benchmark takes all that is its own on this PC and nothing else, or it stays whole. The window removes,
//! `bbench` has no command for it, so this program calls the store itself in a process with the same places.

use std::os::windows::fs::OpenOptionsExt;

use super::*;

/// Run by `main.rs`.
pub const TESTS: &[(&str, fn())] = &[
    (
        "a_removed_benchmark_leaves_nothing_of_its_own_and_takes_nothing_else",
        a_removed_benchmark_leaves_nothing_of_its_own_and_takes_nothing_else,
    ),
    (
        "a_benchmark_is_removed_whole_or_not_at_all",
        a_benchmark_is_removed_whole_or_not_at_all,
    ),
    (
        "a_removal_that_was_cut_short_is_finished_later",
        a_removal_that_was_cut_short_is_finished_later,
    ),
    (
        "a_removal_waits_for_nothing_and_refuses",
        a_removal_waits_for_nothing_and_refuses,
    ),
    (
        "a_note_of_other_work_takes_nothing_of_it",
        a_note_of_other_work_takes_nothing_of_it,
    ),
    (
        "a_removal_goes_through_no_link_to_the_work",
        a_removal_goes_through_no_link_to_the_work,
    ),
    (
        "a_removal_finds_the_work_of_every_pass",
        a_removal_finds_the_work_of_every_pass,
    ),
    (
        "work_without_a_record_stays_and_still_continues",
        work_without_a_record_stays_and_still_continues,
    ),
];

/// `--remove <id>` of this program: `Store::remove_experiment` as the window calls it.
pub fn stand_in_removal(id: &str) {
    let root = PathBuf::from(std::env::var_os("BLENDER_BENCH_ROOT").unwrap());
    let removed = bench::Store::open(&root).and_then(|store| store.remove_experiment(id));
    if let Err(e) = removed {
        print!("{e}");
        std::process::exit(1);
    }
}

/// `Err` is what the user is told.
fn remove(bench: &Bench, id: &str) -> Result<(), String> {
    let mut command = Command::new(std::env::current_exe().unwrap());
    command.args(["--remove", id]);
    bench.set_up(&mut command);
    let (send, output) = mpsc::channel();
    thread::spawn(move || send.send(command.output().unwrap()));
    let output = output
        .recv_timeout(PATIENCE)
        .expect("the removal did not return");
    let said = String::from_utf8_lossy(&output.stdout).into_owned();
    match output.status.code() {
        Some(0) => Ok(()),
        Some(1) => Err(said),
        _ => panic!("{said}{}", String::from_utf8_lossy(&output.stderr)),
    }
}

/// A benchmark that was stopped while its builds were at work: each keeps its session and its work folder.
fn stopped(bench: &Bench, versions: &str) -> String {
    bench.hold();
    let before = count(&bench.stub(), "build-");
    // Else no more than two build at once.
    let args = [
        "start",
        "--case",
        "box",
        "--versions",
        versions,
        "--builds",
        "1",
        "--parallel",
        "4",
        "--by",
        "test",
    ];
    let id: String = bench.ok(&args)["id"].as_str().unwrap().into();
    let all = before + versions.split(',').count();
    wait_until("build", || count(&bench.stub(), "build-") == all);
    bench.ok(&["stop", &id]);
    bench.release();
    id
}

fn folder(bench: &Bench, id: &str) -> PathBuf {
    bench.root.join("experiments").join(id)
}

/// The run folders of the benchmark, by their version.
fn run_dir(bench: &Bench, id: &str, version: &str) -> PathBuf {
    folder(bench, id).join("runs").join(format!("{version}-1"))
}

/// The work folder that the note in `dir` names.
fn work(bench: &Bench, dir: &Path) -> PathBuf {
    let names = fs::read_to_string(dir.join("work.txt")).unwrap();
    bench.root.join("state").join("work").join(names)
}

/// The file that the program keeps of the session in this work folder, wherever it is under `folder`.
fn record(folder: &Path, work: &Path) -> Option<PathBuf> {
    let name = work.file_name().unwrap().to_string_lossy().to_uppercase();
    fs::read_dir(folder).ok()?.flatten().find_map(|entry| {
        let path = entry.path();
        if entry.file_type().unwrap().is_dir() {
            return record(&path, work);
        }
        let text = fs::read_to_string(&path).unwrap_or_default();
        text.to_uppercase().contains(&name).then_some(path)
    })
}

/// The name of the project folder that Claude Code gives to sessions in this folder.
fn project(work: &Path) -> String {
    let name = work.to_string_lossy();
    name.chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect()
}

/// Moves the transcript of a session, and its folder, into another project folder.
fn move_record(record: &Path, to: &Path) -> PathBuf {
    fs::create_dir_all(to).unwrap();
    for part in [record.with_extension(""), record.to_path_buf()] {
        fs::rename(&part, to.join(part.file_name().unwrap())).unwrap();
    }
    to.join(record.file_name().unwrap())
}

/// A program that runs from a folder. Windows deletes no running program, though it can be opened and read.
struct Pinned(Child);

impl Pinned {
    fn in_folder(folder: &Path) -> Self {
        let program = folder.join("pinned.exe");
        let ping = Path::new(&std::env::var_os("SystemRoot").unwrap()).join("System32/PING.EXE");
        fs::copy(ping, &program).unwrap();
        let mut command = Command::new(program);
        command
            .args(["-n", "600", "127.0.0.1"])
            // Not in the folder, which would hold the folder too.
            .current_dir(std::env::temp_dir())
            .stdout(Stdio::null());
        Self(command.spawn().unwrap())
    }
}

impl Drop for Pinned {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Held by another program that lets others read it, and no more.
fn hold_open(file: &Path) -> fs::File {
    fs::File::options()
        .read(true)
        .share_mode(1)
        .open(file)
        .unwrap()
}

fn junction(link: &Path, target: &Path) {
    let linked = Command::new("cmd")
        .args(["/c", "mklink", "/J"])
        .args([link, target])
        .output()
        .unwrap();
    assert!(linked.status.success(), "{linked:?}");
}

fn names(folder: &Path) -> Vec<String> {
    let mut names: Vec<_> = fs::read_dir(folder)
        .unwrap()
        .flatten()
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

fn a_removed_benchmark_leaves_nothing_of_its_own_and_takes_nothing_else() {
    let bench = Bench::new("removal");
    bench.ok(&[
        "version",
        "add",
        "gpt",
        "--title",
        "t",
        "--model",
        "gpt-6.3-astra",
        "--effort",
        "low",
        "--skills",
        "none",
    ]);
    let neighbour = stopped(&bench, "a");
    let id = stopped(&bench, "a,b,gpt");
    let damaged = stopped(&bench, "b");

    let state = bench.root.join("state");
    let claude = state.join("claude/projects");
    let codex = state.join("codex/sessions");
    let [a, b, gpt] = ["a", "b", "gpt"].map(|v| work(&bench, &run_dir(&bench, &id, v)));
    let of_neighbour = work(&bench, &run_dir(&bench, &neighbour, "a"));
    let of_damaged = work(&bench, &run_dir(&bench, &damaged, "b"));
    let kept = [
        record(&claude, &of_neighbour).unwrap(),
        claude.join("work/11111111-2222-3333-4444-555555555555.jsonl"),
        bench.root.join("elsewhere/precious.txt"),
    ];
    for file in &kept[1..] {
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, "mine").unwrap();
    }

    // The session of `a` is in the project folder that is its own, which goes once empty. That of `b` shares one, and
    // that of `gpt` went long ago and left its own, as far as Claude Code is concerned.
    let own = claude.join(project(&a));
    move_record(&record(&claude, &a).unwrap(), &own);
    let of_b = record(&claude, &b).unwrap();
    let of_gpt = record(&codex, &gpt).unwrap();
    let ours = record(&claude, &of_damaged).unwrap();
    let emptied = claude.join(project(&gpt));
    fs::create_dir_all(&emptied).unwrap();
    // Folders of others: one that only ends as a work folder's does, and one that is empty.
    let [a_name, b_name] =
        [a.parent().unwrap(), &a].map(|p| p.file_name().unwrap().to_str().unwrap().to_string());
    let others_folders = [
        claude.join(format!("C--elsewhere-{a_name}-{b_name}")),
        claude.join("alone"),
    ];
    for folder in &others_folders {
        fs::create_dir_all(folder).unwrap();
    }

    // Links that lead out of the benchmark and out of a work folder.
    let elsewhere = bench.root.join("elsewhere");
    junction(&run_dir(&bench, &id, "a").join("link"), &elsewhere);
    junction(&a.join("link"), &elsewhere);
    fs::write(folder(&bench, &damaged).join("experiment.json"), "{").unwrap();

    let others =
        |bench: &Bench| ["cases/box", "versions"].map(|folder| names(&bench.root.join(folder)));
    let before = (others(&bench), bench.states(&neighbour));
    remove(&bench, &id).unwrap();
    remove(&bench, &damaged).unwrap();

    for work in [&a, &b, &gpt, &of_damaged] {
        let parent = work.parent().unwrap();
        assert!(!parent.exists(), "{}", parent.display());
    }
    assert!(!own.exists() && !emptied.exists());
    for folder in &others_folders {
        assert!(folder.is_dir(), "{}", folder.display());
    }
    for record in [&of_b, &of_gpt, &ours] {
        assert!(!record.exists(), "{}", record.display());
    }
    for file in &kept {
        assert!(file.is_file(), "{}", file.display());
    }
    assert!(of_neighbour.is_dir());
    assert_eq!((others(&bench), bench.states(&neighbour)), before);
    let experiments = bench.root.join("experiments");
    assert_eq!(names(&experiments), [".holds", &neighbour]);
    let locks = [format!("{neighbour}.hold")];
    assert_eq!(names(&experiments.join(".holds")), locks);
}

fn a_benchmark_is_removed_whole_or_not_at_all() {
    let bench = Bench::new("removal-refused");
    bench.hold();
    let id = bench.start("a", "1");
    wait_until("build", || count(&bench.stub(), "build-") == 1);
    let work = work(&bench, &run_dir(&bench, &id, "a"));
    let claude = bench.root.join("state/claude/projects");
    let said = remove(&bench, &id).unwrap_err();
    assert!(said.contains("cannot be changed while it runs"), "{said}");
    assert!(folder(&bench, &id).is_dir() && work.is_dir());
    bench.ok(&["stop", &id]);
    bench.release();

    // As a viewer or Blender holds a result, here in the work folder.
    let held = work.join("model.blend");
    fs::write(&held, "").unwrap();
    let open = fs::File::open(&held).unwrap();
    let said = remove(&bench, &id).unwrap_err();
    assert!(said.contains("model.blend open"), "{said}");
    drop(open);
    assert_eq!(bench.states(&id).len(), 1);
    assert!(work.is_dir() && record(&claude, &work).is_some());

    // A transcript that another program has open, as a sync tool can: nothing is gone before it is free.
    let transcript = record(&claude, &work).unwrap();
    let open = hold_open(&transcript);
    let said = remove(&bench, &id).unwrap_err();
    assert!(said.contains("was not removed"), "{said}");
    drop(open);
    assert_eq!(bench.states(&id).len(), 1);
    assert!(work.is_dir() && transcript.is_file());

    remove(&bench, &id).unwrap();
    assert!(!folder(&bench, &id).exists() && !work.exists());
    // Notes that are saved late, as by another window, bring nothing back.
    let store = bench::Store::open(&bench.root).unwrap();
    assert!(store.save_judgement(&id, &Default::default()).is_err());
    assert!(!folder(&bench, &id).exists());
    let said = remove(&bench, &id).unwrap_err();
    assert!(said.contains("there is no benchmark"), "{said}");
    let (code, said) = bench.run(&["wait", &id]);
    assert_eq!(code, 1, "{said}");
}

fn a_removal_that_was_cut_short_is_finished_later() {
    let bench = Bench::new("removal-cut");
    let [first, second, other] = ["a", "a", "b"].map(|v| stopped(&bench, v));
    let claude = bench.root.join("state/claude/projects");
    // A folder of the user's that only looks like one of a removal.
    let mine = folder(&bench, ".removing-x");
    fs::create_dir_all(&mine).unwrap();
    fs::write(mine.join("precious.txt"), "mine").unwrap();

    // Neither folder outside can be removed: as after a crash soon after the benchmark left the list.
    let at_first = work(&bench, &run_dir(&bench, &first, "a"));
    let first_record = record(&claude, &at_first).unwrap();
    let first_session = first_record.with_extension("");
    let pinned = [&at_first, &first_session].map(|folder| Pinned::in_folder(folder));
    let said = remove(&bench, &first).unwrap_err();
    assert!(said.contains("not all that it left"), "{said}");
    assert!(at_first.is_dir() && first_session.is_dir());
    // In the middle: the transcript goes, the work folder does not.
    let at_second = work(&bench, &run_dir(&bench, &second, "a"));
    let second_record = record(&claude, &at_second).unwrap();
    let pinned_later = Pinned::in_folder(&at_second);
    let said = remove(&bench, &second).unwrap_err();
    assert!(said.contains("not all that it left"), "{said}");
    assert!(!second_record.exists() && at_second.is_dir());

    let ids = |bench: &Bench| -> Vec<String> {
        let listed = bench.ok(&["list"]);
        let all = listed["experiments"].as_array().unwrap().iter();
        all.map(|b| b["id"].as_str().unwrap().into()).collect()
    };
    assert_eq!(ids(&bench), [&*other]);
    drop((pinned, pinned_later));
    remove(&bench, &other).unwrap();
    for work in [&at_first, &at_second] {
        assert!(!work.parent().unwrap().exists(), "{}", work.display());
    }
    assert!(!first_record.exists() && !first_session.exists());
    let left = names(&bench.root.join("experiments"));
    assert_eq!(left, [".holds", ".removing-x"]);
    assert!(mine.join("precious.txt").is_file());
}

fn a_removal_waits_for_nothing_and_refuses() {
    let bench = Bench::new("removal-busy");
    let id = stopped(&bench, "a");
    let folder = folder(&bench, &id);
    let lock = |name: &str| {
        let path = folder.join(name);
        let mut options = fs::File::options();
        let file = options.write(true).create(true).truncate(false).open(path);
        let file = file.unwrap();
        file.lock().unwrap();
        file
    };

    // A start under way: it cannot look at the stop, and so does not get any further.
    let stop = lock("stop.lock");
    let mut start = Command::new(env!("CARGO_BIN_EXE_bbench"));
    start
        .args(["continue", &id])
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    bench.set_up(&mut start);
    let mut start = start.spawn().unwrap();
    wait_until("start under way", || is_held(&folder.join("starting")));
    let said = remove(&bench, &id).unwrap_err();
    assert!(said.contains("is using it"), "{said}");
    start.kill().unwrap();
    start.wait().unwrap();
    drop(stop);
    assert!(folder.join("experiment.json").is_file());

    // A ranking being saved: the second save waits for the first, and the removal for neither.
    bench.ok(&["continue", &id]);
    assert_eq!(bench.run(&["wait", &id]).0, 0);
    let first = lock("judgement.lock");
    let root = bench.root.clone();
    let saving = id.clone();
    let second = thread::spawn(move || bench::Store::open(&root).unwrap().judge(&saving));
    let held = bench
        .root
        .join("experiments/.holds")
        .join(format!("{id}.hold"));
    wait_until("save under way", || {
        fs::File::open(&held).is_ok_and(|file| file.try_lock().is_err())
    });
    let whole = names(&folder);
    let said = remove(&bench, &id).unwrap_err();
    assert!(said.contains("is using it"), "{said}");
    drop(first);
    second.join().unwrap().unwrap();
    assert!(whole.iter().all(|name| folder.join(name).exists()));
    remove(&bench, &id).unwrap();
}

fn a_note_of_other_work_takes_nothing_of_it() {
    let bench = Bench::new("removal-note");
    let [other, id] = ["a", "a"].map(|v| stopped(&bench, v));
    let claude = bench.root.join("state/claude/projects");
    let theirs = work(&bench, &run_dir(&bench, &other, "a"));
    let their_record = record(&claude, &theirs).unwrap();
    let ours = work(&bench, &run_dir(&bench, &id, "a"));
    // As a copy of files: the run now tells of the other's session and work.
    copy_folder(&run_dir(&bench, &other, "a"), &run_dir(&bench, &id, "a"));
    remove(&bench, &id).unwrap();
    assert!(theirs.is_dir() && their_record.is_file());
    assert!(!ours.parent().unwrap().exists());
    // The other one goes on, in its session.
    bench.ok(&["continue", &other]);
    assert_eq!(bench.run(&["wait", &other]).0, 0);
}

fn a_removal_goes_through_no_link_to_the_work() {
    let bench = Bench::new("removal-link");
    let id = stopped(&bench, "a");
    let at = work(&bench, &run_dir(&bench, &id, "a"));
    let all = bench.root.join("state").join("work");
    let moved = bench.root.join("moved");
    fs::rename(&all, &moved).unwrap();
    junction(&all, &moved);
    let inside = moved.join(at.strip_prefix(&all).unwrap()).join("sentinel");
    fs::write(&inside, "").unwrap();
    let said = remove(&bench, &id).unwrap_err();
    assert!(said.contains("is a link"), "{said}");
    assert!(inside.is_file() && folder(&bench, &id).is_dir());
    fs::remove_dir(&all).unwrap();
    fs::rename(&moved, &all).unwrap();
    // `experiments` may be a link, made on purpose.
    let experiments = bench.root.join("experiments");
    let elsewhere = bench.root.join("experiments-elsewhere");
    fs::rename(&experiments, &elsewhere).unwrap();
    junction(&experiments, &elsewhere);
    remove(&bench, &id).unwrap();
    assert!(!at.parent().unwrap().exists() && !elsewhere.join(&id).exists());
}

fn a_removal_finds_the_work_of_every_pass() {
    let bench = Bench::new("removal-passes");
    let id = bench.start("a", "1");
    assert_eq!(bench.run(&["wait", &id]).0, 0);
    fs::write(bench.stub().join("hold-review"), "").unwrap();
    bench.ok(&["review", &id, "--by", "test"]);
    wait_until("reviewer", || count(&bench.stub(), "prompt-") == 1);
    let review = folder(&bench, &id).join("reviews/review-1");
    let first = work(&bench, &review);
    // Held by another program, so that its folder stays after its pass.
    fs::write(first.join("held.txt"), "").unwrap();
    let open = hold_open(&first.join("held.txt"));
    fs::remove_file(bench.stub().join("hold-review")).unwrap();
    assert_eq!(bench.run(&["wait", &id]).0, 0);
    drop(open);
    assert!(first.is_dir() && work(&bench, &review) != first);
    remove(&bench, &id).unwrap();
    assert!(!first.parent().unwrap().exists());
}

fn work_without_a_record_stays_and_still_continues() {
    let bench = Bench::new("removal-old");
    let claude = bench.root.join("state/claude/projects");
    let [goes_on, id] = ["a", "b"].map(|v| stopped(&bench, v));
    // As 0.1.0 left them: a note, and no record of whose the work folder is.
    let _ = fs::remove_dir_all(bench.root.join("state/owners"));
    bench.ok(&["continue", &goes_on]);
    assert_eq!(bench.run(&["wait", &goes_on]).0, 0);
    assert_eq!(bench.states(&goes_on)[0].0, "done");

    let at = work(&bench, &run_dir(&bench, &id, "b"));
    let transcript = record(&claude, &at).unwrap();
    let said = remove(&bench, &id).unwrap_err();
    assert!(said.contains("not all that it left"), "{said}");
    assert!(said.contains(&*at.to_string_lossy()), "{said}");
    assert!(!folder(&bench, &id).exists());
    assert!(at.is_dir() && transcript.is_file());
}
