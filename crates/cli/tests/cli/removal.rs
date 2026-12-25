//! A removed benchmark takes all that is its own on this PC and nothing else, or it stays whole. The window removes,
//! `bbench` has no command for it, so this program calls the store itself in a process with the same places.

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
    let output = command.output().unwrap();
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

    // The session of `a` has a project folder of its own, which goes once it is empty. That of `b` shares one.
    let alone = claude.join("alone");
    fs::create_dir_all(&alone).unwrap();
    let of_a = record(&claude, &a).unwrap();
    for part in [of_a.with_extension(""), of_a.clone()] {
        fs::rename(&part, alone.join(part.file_name().unwrap())).unwrap();
    }
    let of_b = record(&claude, &b).unwrap();
    let of_gpt = record(&codex, &gpt).unwrap();
    let ours = record(&claude, &of_damaged).unwrap();
    // A transcript that went long ago left its folder, which is named after the work folder.
    let parts: Vec<_> = a
        .components()
        .rev()
        .take(2)
        .map(|p| p.as_os_str().to_string_lossy().into_owned())
        .collect();
    let emptied = claude.join(format!("C--state-work-{}-{}", parts[1], parts[0]));
    fs::create_dir_all(&emptied).unwrap();

    // What a review leaves is its work folder.
    let review = folder(&bench, &id).join("reviews/r");
    fs::create_dir_all(&review).unwrap();
    let names_of_review = r"aaaaaaaaaaaaaaaa\bbbbbbbbbbbbbbbb";
    fs::write(review.join("work.txt"), names_of_review).unwrap();
    let of_review = state.join("work").join(names_of_review);
    fs::create_dir_all(&of_review).unwrap();
    fs::write(of_review.join("schema.json"), "{}").unwrap();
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

    assert_eq!(
        names(&bench.root.join("experiments")),
        std::slice::from_ref(&neighbour)
    );
    for work in [&a, &b, &gpt, &of_review, &of_damaged] {
        let parent = work.parent().unwrap();
        assert!(!parent.exists(), "{}", parent.display());
    }
    assert!(!alone.exists() && !emptied.exists());
    for record in [&of_b, &of_gpt, &ours] {
        assert!(!record.exists(), "{}", record.display());
    }
    for file in &kept {
        assert!(file.is_file(), "{}", file.display());
    }
    assert!(of_neighbour.is_dir());
    assert_eq!((others(&bench), bench.states(&neighbour)), before);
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
    let cut = stopped(&bench, "a");
    let other = stopped(&bench, "b");
    let claude = bench.root.join("state/claude/projects");
    let work = work(&bench, &run_dir(&bench, &cut, "a"));
    let record = record(&claude, &work).unwrap();

    // As after a crash right after the folder was renamed.
    let left = folder(&bench, &format!(".removing-{cut}-1"));
    fs::rename(folder(&bench, &cut), &left).unwrap();
    let listed = bench.ok(&["list"]);
    let ids: Vec<_> = listed["experiments"]
        .as_array()
        .unwrap()
        .iter()
        .map(|b| b["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, [&*other]);

    remove(&bench, &other).unwrap();
    assert!(!left.exists() && !work.parent().unwrap().exists() && !record.exists());
}
