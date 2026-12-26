//! A build whose session is cut off goes on in that session, and is never paid for again without a word.

use std::io::BufRead as _;
use std::os::windows::fs::OpenOptionsExt;

use super::*;

/// Run by `main.rs`.
pub const TESTS: &[(&str, fn())] = &[
    (
        "a_cut_build_that_goes_on_shows_the_model_it_had_written",
        a_cut_build_that_goes_on_shows_the_model_it_had_written,
    ),
    (
        "a_stopped_build_goes_on_in_the_same_session",
        a_stopped_build_goes_on_in_the_same_session,
    ),
    ("a_killed_worker_goes_on_too", a_killed_worker_goes_on_too),
    (
        "a_usage_limit_after_some_work_goes_on_in_the_time_that_is_left",
        a_usage_limit_after_some_work_goes_on_in_the_time_that_is_left,
    ),
    (
        "a_session_that_cannot_be_gone_on_with_is_not_paid_again_until_asked",
        a_session_that_cannot_be_gone_on_with_is_not_paid_again_until_asked,
    ),
    (
        "an_again_that_could_not_be_saved_is_built_once_by_continue",
        an_again_that_could_not_be_saved_is_built_once_by_continue,
    ),
    (
        "a_session_of_another_folder_is_neither_gone_on_with_nor_removed",
        a_session_of_another_folder_is_neither_gone_on_with_nor_removed,
    ),
    (
        "a_try_that_spent_nothing_starts_afresh",
        a_try_that_spent_nothing_starts_afresh,
    ),
    (
        "a_quick_silent_end_is_not_paid_for_again",
        a_quick_silent_end_is_not_paid_for_again,
    ),
    (
        "a_codex_session_whose_id_is_lost_is_found_by_its_work_folder",
        a_codex_session_whose_id_is_lost_is_found_by_its_work_folder,
    ),
    (
        "a_codex_session_without_its_note_is_found_in_its_log",
        a_codex_session_without_its_note_is_found_in_its_log,
    ),
    (
        "an_unreadable_record_leaves_the_run_waiting",
        an_unreadable_record_leaves_the_run_waiting,
    ),
    (
        "no_session_goes_through_a_link_to_the_work",
        no_session_goes_through_a_link_to_the_work,
    ),
    (
        "a_cut_run_is_built_anew_when_asked",
        a_cut_run_is_built_anew_when_asked,
    ),
    (
        "a_cut_run_can_be_left_out_unpaid",
        a_cut_run_can_be_left_out_unpaid,
    ),
    (
        "a_locked_file_never_costs_an_again_both_sessions",
        a_locked_file_never_costs_an_again_both_sessions,
    ),
];

/// What the builds were started with, in their order: of one program, told by its first argument.
pub fn calls(bench: &Bench, first: &str) -> Vec<Value> {
    let mut files: Vec<PathBuf> = fs::read_dir(bench.stub())
        .unwrap()
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            let name = path.file_name().unwrap().to_string_lossy();
            name.starts_with("call-")
        })
        .collect();
    files.sort();
    files
        .iter()
        .map(|file| serde_json::from_slice::<Value>(&fs::read(file).unwrap()).unwrap())
        .filter(|call| call["args"][0] == first)
        .collect()
}

pub fn args(call: &Value) -> Vec<&str> {
    call["args"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| a.as_str().unwrap())
        .collect()
}

/// The argument after `name`.
fn after<'a>(call: &'a Value, name: &str) -> Option<&'a str> {
    let args = args(call);
    let at = args.iter().position(|a| *a == name)?;
    args.get(at + 1).copied()
}

/// `--renders <id>` of this program: whether the live page has a render of the first run, as the window asks.
pub fn stand_in_renders(id: &str) {
    let root = PathBuf::from(std::env::var_os("BLENDER_BENCH_ROOT").unwrap());
    let experiment = bench::Store::open(&root).unwrap().experiment(id).unwrap();
    print!(
        "{}",
        bench::Renders::new(&experiment.runs[0]).look().is_some()
    );
}

pub fn shows_render(bench: &Bench, id: &str) -> bool {
    let mut command = Command::new(std::env::current_exe().unwrap());
    command.args(["--renders", id]);
    bench.set_up(&mut command);
    let output = command.output().unwrap();
    assert!(output.status.success(), "{output:?}");
    output.stdout == b"true"
}

/// A PNG as a render of Blender, written a while ago.
pub fn write_render(file: &Path) {
    let chunk = |kind: &str, data: &[u8]| {
        let length = (data.len() as u32).to_be_bytes();
        [&length[..], kind.as_bytes(), data, &[0; 4]].concat()
    };
    let png = [
        b"\x89PNG\r\n\x1a\n".to_vec(),
        chunk("IHDR", &[0, 0, 0, 8, 0, 0, 0, 8, 8, 6, 0, 0, 0]),
        chunk("tEXt", b"RenderTime\x0000:01.00"),
        chunk("IDAT", b"x"),
        b"\0\0\0\0IEND\xae\x42\x60\x82".to_vec(),
    ];
    fs::write(file, png.concat()).unwrap();
    let written = fs::File::options().write(true).open(file).unwrap();
    let before = std::time::SystemTime::now() - Duration::from_secs(10);
    written.set_modified(before).unwrap();
}

pub fn runs(bench: &Bench, id: &str) -> Vec<Value> {
    bench.ok(&["show", id])["runs"].as_array().unwrap().clone()
}

fn waits(bench: &Bench, id: &str) {
    let (code, said) = bench.run(&["wait", id]);
    assert_eq!(
        (code, &said["result"]),
        (3, &"stands-still".into()),
        "{said}"
    );
}

pub fn finishes(bench: &Bench, id: &str) {
    let (code, said) = bench.run(&["wait", id]);
    assert_eq!((code, &said["result"]), (0, &"finished".into()), "{said}");
}

/// Until the `n`th stand-in build since the start waits to be released. One that was killed leaves its mark.
fn building(bench: &Bench, n: usize) {
    wait_until("build", || count(&bench.stub(), "build-") == n);
}

/// What the app follows of the first run of this benchmark: for each line that it is given, what a look brought. It
/// runs in a process of its own, which looks for the work folder in the places of the test's "PC".
pub fn follow(id: &str) {
    let root = PathBuf::from(std::env::var_os("BLENDER_BENCH_ROOT").unwrap());
    let store = bench::Store::open(&root).unwrap();
    let experiment = store.experiment(id).unwrap();
    let mut models = bench::Models::new(&experiment.runs[0]);
    for line in std::io::stdin().lines() {
        line.unwrap();
        let bytes = models.look(None);
        let name = bytes.map(|bytes| {
            let json: Value = serde_json::from_slice(&bytes[20..]).unwrap();
            json["nodes"][0]["name"].as_str().unwrap().to_owned()
        });
        println!("{}", name.unwrap_or_else(|| "-".into()));
    }
}

/// A whole GLB with a triangle of this name, by its JSON, written `age` seconds ago where a build writes its model.
fn write_model(folder: &Path, name: &str, age: u64) {
    let json = serde_json::json!({
        "nodes": [{ "name": name, "mesh": 0 }],
        "meshes": [{ "primitives": [{ "attributes": { "POSITION": 0 } }] }],
        "accessors": [{ "count": 3 }],
    })
    .to_string();
    let text = json.len() as u32;
    let bytes = [
        b"glTF\x02\0\0\0",
        &(20 + text).to_le_bytes()[..],
        &text.to_le_bytes(),
        b"JSON",
        json.as_bytes(),
    ]
    .concat();
    fs::create_dir_all(folder.join("out")).unwrap();
    let file = folder.join("out/model.glb");
    fs::write(&file, bytes).unwrap();
    let written = fs::File::options().write(true).open(file).unwrap();
    let at = std::time::SystemTime::now() - Duration::from_secs(age);
    written.set_modified(at).unwrap();
}

fn a_cut_build_that_goes_on_shows_the_model_it_had_written() {
    let bench = Bench::new("resume-model");
    bench.hold();
    let id = bench.start("a", "1");
    building(&bench, 1);
    let folder = |call: &Value| PathBuf::from(call["cwd"].as_str().unwrap());
    let work = folder(&calls(&bench, "-p")[0]);
    write_model(&work, "first", 60);
    bench.ok(&["stop", &id]);
    bench.ok(&["continue", &id]);
    building(&bench, 2);
    // The same session, in the same folder.
    let again = &calls(&bench, "-p")[1];
    assert!(args(again).contains(&"--resume"), "{again}");
    assert_eq!(folder(again), work);

    let mut command = Command::new(std::env::current_exe().unwrap());
    command.args(["--follow", &id]);
    bench.set_up(&mut command);
    let mut follower = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut ask = follower.stdin.take().unwrap();
    let mut said = std::io::BufReader::new(follower.stdout.take().unwrap()).lines();
    let mut look = || {
        writeln!(ask).unwrap();
        said.next().unwrap().unwrap()
    };
    assert_eq!(look(), "first");
    assert_eq!(look(), "-");
    write_model(&work, "second", 30);
    assert_eq!(look(), "second");
    drop(ask);
    assert!(follower.wait().unwrap().success());
    bench.ok(&["stop", &id]);
}

fn a_stopped_build_goes_on_in_the_same_session() {
    let bench = Bench::new("resume");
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
    bench.hold();
    let id = bench.start("a,gpt", "1");
    building(&bench, 2);
    bench.ok(&["stop", &id]);
    let first = runs(&bench, &id);
    for run in &first {
        assert_eq!(
            (&run["state"], &run["reason"], &run["lost"]),
            (&"waiting".into(), &"Stopped".into(), &false.into()),
            "{run}"
        );
        assert!(run["seconds"].as_f64().unwrap() > 0.0, "{run}");
    }
    assert_eq!(
        (&first[0]["cached"], &first[1]["cached"]),
        (&0.8.into(), &Value::Null)
    );

    // What the cleaning must leave: another session's files, and what is behind a junction.
    let claude = after(&calls(&bench, "-p")[0], "--session-id")
        .unwrap()
        .to_string();
    let state = bench.root.join("state");
    let other = "11111111-2222-3333-4444-555555555555";
    let project = state.join("claude/projects/work");
    let day = state.join("codex/sessions/2026/01/01");
    let elsewhere = bench.root.join("elsewhere");
    fs::create_dir_all(&elsewhere).unwrap();
    let kept = [
        project.join(format!("{other}.jsonl")),
        day.join(format!("rollout-2026-01-01T00-00-00-{other}.jsonl")),
        elsewhere.join(format!("{claude}.jsonl")),
        // Of the session's name, in a project without a record of it.
        state.join(format!("claude/projects/other/{claude}.bak")),
        state.join(format!("claude/projects/other/{claude}/tool.txt")),
    ];
    for file in &kept {
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, "").unwrap();
    }
    let linked = Command::new("cmd")
        .args(["/c", "mklink", "/J"])
        .args([&state.join(r"claude\projects\linked"), &elsewhere])
        .output()
        .unwrap();
    assert!(linked.status.success(), "{linked:?}");

    // A second cut.
    bench.ok(&["continue", &id]);
    building(&bench, 4);
    bench.ok(&["stop", &id]);
    let second = runs(&bench, &id);
    for (before, run) in first.iter().zip(&second) {
        assert_eq!(run["resumed"], 1, "{run}");
        assert!(
            run["seconds"].as_f64() > before["seconds"].as_f64(),
            "{run}"
        );
    }

    bench.release();
    bench.ok(&["continue", &id]);
    finishes(&bench, &id);
    let done = runs(&bench, &id);
    for (before, run) in second.iter().zip(&done) {
        assert_eq!((&run["resumed"], &run["lost"]), (&2.into(), &false.into()));
        assert!(
            run["seconds"].as_f64() > before["seconds"].as_f64(),
            "{run}"
        );
        // Nothing of a part is lost.
        let dir = Path::new(run["dir"].as_str().unwrap());
        assert!(dir.join("log.1.jsonl").is_file() && dir.join("log.2.jsonl").is_file());
    }
    // What the killed parts of Claude Code spent is in no total; Codex's total holds them, and counts once.
    assert_eq!(
        (&done[0]["cost_usd"], &done[0]["turns"]),
        (&Value::Null, &0.into())
    );
    let cost = done[1]["cost_usd"].as_f64().unwrap();
    assert!((cost - 1.2).abs() < 1e-9, "{cost}");
    assert_eq!(done[1]["turns"], 3);
    assert_eq!(
        (&done[0]["cached"], &done[1]["cached"]),
        (&0.8.into(), &0.0.into())
    );

    let builds = calls(&bench, "-p");
    assert_eq!(builds.len(), 3);
    for call in &builds[1..] {
        assert_eq!(after(call, "--resume"), Some(claude.as_str()));
        assert!(!args(call).contains(&"--session-id"));
        assert_eq!(call["cwd"], builds[0]["cwd"]);
        let prompt = call["prompt"].as_str().unwrap();
        assert!(prompt.contains("interrupted") && !prompt.contains("A box"));
    }
    assert!(!args(&builds[0]).contains(&"--no-session-persistence"));

    let builds = calls(&bench, "exec");
    assert_eq!(builds.len(), 3);
    let thread = after(&builds[1], "resume").unwrap();
    for call in &builds[1..] {
        let args = args(call);
        assert_eq!(args[args.len() - 3..], ["resume", thread, "-"]);
        for refused in ["--no-subagents", "--no-read-memories", "--ephemeral"] {
            assert!(!args.contains(&refused), "{refused}");
        }
        assert!(args.contains(&"memories.use_memories=false"));
        assert!(args.contains(&"--dangerously-bypass-approvals-and-sandbox"));
        assert_eq!(call["cwd"], builds[0]["cwd"]);
    }

    // The session's own files are gone, and only they.
    assert!(!project.join(format!("{claude}.jsonl")).exists());
    assert!(!project.join(&claude).exists());
    let rollouts = fs::read_dir(&day).unwrap().count();
    assert_eq!(rollouts, 1);
    for file in &kept {
        assert!(file.is_file(), "{}", file.display());
    }
    assert!(!Path::new(builds[0]["cwd"].as_str().unwrap()).exists());
}

fn a_killed_worker_goes_on_too() {
    let bench = Bench::new("killed");
    bench.hold();
    let (id, folder) = control::created(&bench);
    // As `Store::start` launches it, so that this test has its process to kill.
    let token = format!("start-{}-1", std::process::id());
    fs::write(folder.join(&token), "").unwrap();
    let mut command = Command::new(env!("CARGO_BIN_EXE_bbench"));
    command
        .arg("--bench-worker")
        .arg(&bench.root)
        .args([&id, &token]);
    bench.set_up(&mut command);
    let mut worker = command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    building(&bench, 1);
    worker.kill().unwrap();
    worker.wait().unwrap();
    wait_until("lock of the dead worker", || !is_held(&folder.join("lock")));

    bench.ok(&["continue", &id]);
    building(&bench, 2);
    bench.release();
    finishes(&bench, &id);
    let run = &runs(&bench, &id)[0];
    assert_eq!(
        (&run["state"], &run["resumed"]),
        (&"done".into(), &1.into())
    );
    assert!(run["seconds"].as_f64().unwrap() > 0.0, "{run}");
    let builds = calls(&bench, "-p");
    assert_eq!(builds.len(), 2);
    assert_eq!(
        after(&builds[1], "--resume"),
        after(&builds[0], "--session-id")
    );
    assert_eq!(builds[1]["cwd"], builds[0]["cwd"]);
}

fn a_usage_limit_after_some_work_goes_on_in_the_time_that_is_left() {
    let bench = Bench::new("midway");
    let limit = bench.stub().join("limit-mid");
    fs::write(&limit, "").unwrap();
    let id = bench.start("a", "1");
    waits(&bench, &id);
    let run = &runs(&bench, &id)[0];
    assert_eq!(
        (&run["state"], &run["reason"], &run["lost"]),
        (
            &"waiting".into(),
            &"Claude Code: You've hit your limit".into(),
            &false.into()
        ),
        "{run}"
    );
    bench.ok(&["continue", &id]);
    finishes(&bench, &id);
    let run = &runs(&bench, &id)[0];
    // The cost is a total of the session, the turns are of each part.
    assert_eq!(
        (&run["cost_usd"], &run["turns"], &run["model_seconds"]),
        (&0.5.into(), &5.into(), &1.0.into()),
        "{run}"
    );
    assert_eq!(run["resumed"], 1);
    assert_eq!(calls(&bench, "-p").len(), 2);

    // A case of 5 minutes, and 400 seconds used.
    fs::write(&limit, "").unwrap();
    let id = bench.start("a", "1");
    waits(&bench, &id);
    let file = bench
        .root
        .join("experiments")
        .join(&id)
        .join("runs/a-1/outcome.json");
    let mut outcome: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    outcome["seconds"] = 400.0.into();
    fs::write(&file, outcome.to_string()).unwrap();
    bench.ok(&["continue", &id]);
    finishes(&bench, &id);
    let run = &runs(&bench, &id)[0];
    assert_eq!(
        (&run["state"], &run["reason"], &run["seconds"]),
        (&"failed".into(), &"Out of time".into(), &400.0.into()),
        "{run}"
    );
    assert_eq!(calls(&bench, "-p").len(), 3);
}

fn a_session_that_cannot_be_gone_on_with_is_not_paid_again_until_asked() {
    let bench = Bench::new("unresumable");
    bench.hold();
    let id = bench.start("a", "1");
    building(&bench, 1);
    let again = ["again", id.as_str(), "--run", "a-1"];
    let refused = |why: &str| {
        let (code, said) = bench.run(&again);
        assert_eq!(code, 1, "{said}");
        assert!(said["error"].as_str().unwrap().contains(why), "{said}");
    };
    refused("while it runs");
    bench.ok(&["stop", &id]);

    fs::remove_dir_all(bench.root.join("state/claude/projects")).unwrap();
    bench.release();
    bench.ok(&["continue", &id]);
    waits(&bench, &id);
    let run = &runs(&bench, &id)[0];
    assert_eq!(
        (&run["state"], &run["lost"]),
        (&"waiting".into(), &true.into())
    );
    let reason = run["reason"].as_str().unwrap();
    assert!(reason.contains("spends one more session"), "{reason}");
    // Without its record nothing is gone on with, and no program is started to find out.
    assert!(reason.contains("does not know it"), "{reason}");
    assert_eq!(calls(&bench, "-p").len(), 1);
    bench.ok(&["continue", &id]);
    waits(&bench, &id);
    assert_eq!(calls(&bench, "-p").len(), 1);
    assert_eq!(runs(&bench, &id)[0]["lost"], true);

    let said = bench.ok(&again);
    assert_eq!(said["spends"][0]["account"], "Claude allowance", "{said}");
    assert_eq!(said["spends"][0]["builds"], 1, "{said}");
    finishes(&bench, &id);
    let run = &runs(&bench, &id)[0];
    assert_eq!(
        (&run["state"], &run["lost"], &run["resumed"]),
        (&"done".into(), &false.into(), &0.into())
    );
    let builds = calls(&bench, "-p");
    assert_eq!(builds.len(), 2);
    let new = after(&builds[1], "--session-id").unwrap();
    assert_ne!(Some(new), after(&builds[0], "--session-id"));

    // Cut before there was a note of the session: its log shows work, and nothing says which session it was.
    let (id, folder) = control::created(&bench);
    let run = folder.join("runs/a-1");
    let log = r#"{"type":"assistant","message":{"model":"claude-a"}}"#;
    fs::write(run.join("log.jsonl"), log).unwrap();
    fs::write(run.join("outcome.json"), r#"{"state":"building"}"#).unwrap();
    bench.ok(&["continue", &id]);
    waits(&bench, &id);
    assert_eq!(runs(&bench, &id)[0]["lost"], true);
    assert_eq!(calls(&bench, "-p").len(), 2);
}

fn an_again_that_could_not_be_saved_is_built_once_by_continue() {
    let bench = Bench::new("again-unsaved");
    let new = bench::NewExperiment {
        title: String::new(),
        case: "box".into(),
        versions: vec!["a".into()],
        repeats: 2,
        parallel: 1,
        minutes: None,
        by: "test".into(),
        review: None,
        human_first: false,
    };
    let store = bench::Store::open(&bench.root).unwrap();
    let id = store.create(&new).unwrap();
    // A second build that was cut with nothing to say which session it was.
    let run = bench.root.join("experiments").join(&id).join("runs/a-2");
    let log = r#"{"type":"assistant","message":{"model":"claude-a"}}"#;
    fs::write(run.join("log.jsonl"), log).unwrap();
    fs::write(run.join("outcome.json"), r#"{"state":"building"}"#).unwrap();
    bench.hold();
    bench.ok(&["continue", &id]);
    building(&bench, 1);
    bench.ok(&["stop", &id]);

    // Read but not replaced: of the `again` only the note gets to disk. A stop comes before its turn.
    let unsaved = fs::File::options()
        .read(true)
        .share_mode(1)
        .open(run.join("outcome.json"))
        .unwrap();
    bench.ok(&["again", &id, "--run", "a-2"]);
    building(&bench, 2);
    bench.ok(&["stop", &id]);
    drop(unsaved);
    assert_eq!(runs(&bench, &id)[1]["lost"], true);

    bench.release();
    bench.ok(&["continue", &id]);
    finishes(&bench, &id);
    // One new session for each build, and none twice.
    let builds = calls(&bench, "-p");
    let new = |call: &&Value| after(call, "--session-id").is_some();
    assert_eq!(builds.iter().filter(new).count(), 2);
}

fn a_session_of_another_folder_is_neither_gone_on_with_nor_removed() {
    let bench = Bench::new("foreign");
    bench.hold();
    let id = bench.start("a", "1");
    building(&bench, 1);
    bench.ok(&["stop", &id]);

    // A damaged note names a session of the owner's own work.
    let other = "11111111-2222-4333-8444-555555555555";
    let project = bench.root.join("state/claude/projects/other");
    let transcript = project.join(format!("{other}.jsonl"));
    fs::create_dir_all(project.join(other)).unwrap();
    fs::write(&transcript, r#"{"type":"user","cwd":"C:\\mine"}"#).unwrap();
    let note = bench
        .root
        .join("experiments")
        .join(&id)
        .join("runs/a-1/session.txt");
    let used = fs::read_to_string(&note).unwrap();
    let used = used.lines().nth(1).unwrap();
    fs::write(&note, format!("{other}\n{used}\n")).unwrap();

    bench.release();
    bench.ok(&["continue", &id]);
    waits(&bench, &id);
    assert_eq!(runs(&bench, &id)[0]["lost"], true);
    assert_eq!(calls(&bench, "-p").len(), 1);
    bench.ok(&["again", &id, "--run", "a-1"]);
    finishes(&bench, &id);
    assert!(transcript.is_file() && project.join(other).is_dir());
}

fn a_try_that_spent_nothing_starts_afresh() {
    let bench = Bench::new("unspent");
    fs::write(bench.stub().join("limit-first"), "").unwrap();
    let id = bench.start("a", "1");
    waits(&bench, &id);
    let run = &runs(&bench, &id)[0];
    assert_eq!(
        (&run["state"], &run["lost"]),
        (&"waiting".into(), &false.into())
    );
    // There is no session to give up.
    let (code, said) = bench.run(&["again", &id, "--run", "a-1"]);
    assert_eq!(code, 1, "{said}");
    assert!(
        said["error"].as_str().unwrap().contains("holds no session"),
        "{said}"
    );
    bench.ok(&["continue", &id]);
    finishes(&bench, &id);
    assert_eq!(runs(&bench, &id)[0]["resumed"], 0);
    let builds = calls(&bench, "-p");
    assert_eq!(builds.len(), 2);
    let [first, second] = [0, 1].map(|n| after(&builds[n], "--session-id").unwrap());
    assert_ne!(first, second);
    // Also the session that was given up leaves no transcript.
    let left = count(&bench.root.join("state/claude/projects/work"), "");
    assert_eq!(left, 0);
}

/// However fast it was and without a word: nothing of that proves that nothing was spent.
fn a_quick_silent_end_is_not_paid_for_again() {
    let bench = Bench::new("silent");
    fs::write(bench.stub().join("die-silent"), "").unwrap();
    let id = bench.start("a", "1");
    waits(&bench, &id);
    bench.ok(&["continue", &id]);
    waits(&bench, &id);
    let run = &runs(&bench, &id)[0];
    assert_eq!(run["lost"], true, "{run}");
    assert_eq!(calls(&bench, "-p").len(), 1);
}

/// As a worker that was killed leaves it, and the note gone too.
fn a_codex_session_without_its_note_is_found_in_its_log() {
    let bench = Bench::new("no-note");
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
    bench.hold();
    let cut = |state: Value| {
        // Before the start: its build can be there when that returns.
        let n = count(&bench.stub(), "build-") + 1;
        let id = bench.start("gpt", "1");
        building(&bench, n);
        bench.ok(&["stop", &id]);
        let run = bench.root.join("experiments").join(&id).join("runs/gpt-1");
        fs::remove_file(run.join("session.txt")).unwrap();
        let file = run.join("outcome.json");
        let mut outcome: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
        // With a start of 100 seconds ago, the log tells that they were used.
        outcome = match state["started"].as_bool() {
            Some(true) => serde_json::json!(
                { "state": "building", "started": outcome["started"].as_u64().unwrap() - 100 }
            ),
            _ => state,
        };
        fs::write(file, outcome.to_string()).unwrap();
        (id, run)
    };

    let (id, run) = cut(serde_json::json!({ "started": true }));
    // Without any time that is known, it gets none anew.
    let (timeless, _) = cut(serde_json::json!({ "state": "building" }));
    bench.release();
    bench.ok(&["continue", &timeless]);
    waits(&bench, &timeless);
    assert_eq!(runs(&bench, &timeless)[0]["lost"], true);
    assert_eq!(calls(&bench, "exec").len(), 2);

    bench.ok(&["continue", &id]);
    finishes(&bench, &id);
    let done = &runs(&bench, &id)[0];
    assert_eq!(done["resumed"], 1, "{done}");
    assert!(done["seconds"].as_f64().unwrap() >= 100.0, "{done}");
    let builds = calls(&bench, "exec");
    assert_eq!(builds.len(), 3);
    let resumed = args(&builds[2]);
    let thread = after(&builds[2], "resume").unwrap();
    assert_eq!(resumed[resumed.len() - 3..], ["resume", thread, "-"]);
    let first = fs::read_to_string(run.join("log.1.jsonl")).unwrap();
    assert!(first.contains(thread), "{first}");
}

fn a_codex_session_whose_id_is_lost_is_found_by_its_work_folder() {
    let bench = Bench::new("codex-no-id");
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
    bench.hold();
    let cut = || {
        let n = count(&bench.stub(), "build-") + 1;
        let id = bench.start("gpt", "1");
        building(&bench, n);
        let run = bench.root.join("experiments").join(&id).join("runs/gpt-1");
        // The id is in the note while the build is still at work.
        let note = run.join("session.txt");
        wait_until("the id in the note", || {
            fs::read_to_string(&note).is_ok_and(|note| !note.starts_with('\n'))
        });
        let said = fs::read_to_string(&note).unwrap();
        let thread = said.lines().next().unwrap().to_string();
        bench.ok(&["stop", &id]);
        // As a power cut early in the session leaves it: no id in the note, and nothing of the log.
        fs::write(&note, "\n0\n").unwrap();
        fs::write(run.join("log.jsonl"), "").unwrap();
        fs::write(run.join("outcome.json"), r#"{"state":"building"}"#).unwrap();
        (id, thread)
    };
    let (id, thread) = cut();
    let (twice, other) = cut();
    // A second record that names the work folder of `twice`: which session is its own cannot be told.
    let day = bench.root.join("state/codex/sessions/2026/01/01");
    let second = "11111111-2222-4333-8444-555555555555";
    let rollout = day.join(format!("rollout-2026-01-01T00-00-00-{other}.jsonl"));
    let text = fs::read_to_string(&rollout).unwrap();
    let copy = day.join(format!("rollout-2026-01-01T00-00-00-{second}.jsonl"));
    fs::write(copy, text.replace(&other, second)).unwrap();
    bench.release();

    bench.ok(&["continue", &twice]);
    waits(&bench, &twice);
    assert_eq!(runs(&bench, &twice)[0]["lost"], true);
    assert_eq!(calls(&bench, "exec").len(), 2);

    bench.ok(&["continue", &id]);
    finishes(&bench, &id);
    assert_eq!(runs(&bench, &id)[0]["resumed"], 1);
    let builds = calls(&bench, "exec");
    assert_eq!(after(&builds[2], "resume"), Some(&*thread));

    // A record that cannot be read could be a second one: the run with a lost id waits, and only that one.
    bench.hold();
    let n = count(&bench.stub(), "build-") + 2;
    let both = bench.start("gpt,a", "1");
    building(&bench, n);
    let run = bench
        .root
        .join("experiments")
        .join(&both)
        .join("runs/gpt-1");
    let note = run.join("session.txt");
    wait_until("the id in the note", || {
        fs::read_to_string(&note).is_ok_and(|note| !note.starts_with('\n'))
    });
    let said = fs::read_to_string(&note).unwrap();
    let thread = said.lines().next().unwrap();
    bench.ok(&["stop", &both]);
    fs::write(&note, "\n0\n").unwrap();
    fs::write(run.join("log.jsonl"), "").unwrap();
    fs::write(run.join("outcome.json"), r#"{"state":"building"}"#).unwrap();
    bench.release();
    let unread = day.join(format!("rollout-2026-01-02T00-00-00-{second}.jsonl"));
    fs::write(&unread, "{}").unwrap();
    let held = fs::File::options()
        .read(true)
        .share_mode(0)
        .open(&unread)
        .unwrap();
    let sessions = calls(&bench, "exec").len();
    bench.ok(&["continue", &both]);
    waits(&bench, &both);
    let [gpt, a] = &runs(&bench, &both)[..] else {
        panic!("two runs");
    };
    assert_eq!(
        (&gpt["state"], &gpt["lost"]),
        (&"waiting".into(), &false.into()),
        "{gpt}"
    );
    let reason = gpt["reason"].as_str().unwrap();
    assert!(reason.contains("continue to try again"), "{reason}");
    assert_eq!(
        (&a["state"], &a["resumed"]),
        (&"done".into(), &1.into()),
        "{a}"
    );
    assert_eq!(calls(&bench, "exec").len(), sessions);
    drop(held);
    bench.ok(&["continue", &both]);
    finishes(&bench, &both);
    let builds = calls(&bench, "exec");
    assert_eq!(after(&builds[sessions], "resume"), Some(thread));
}

/// Another program holds the transcript: that says nothing of whose it is.
fn an_unreadable_record_leaves_the_run_waiting() {
    let bench = Bench::new("unreadable");
    bench.hold();
    let id = bench.start("a", "1");
    building(&bench, 1);
    bench.ok(&["stop", &id]);
    bench.release();
    let session = after(&calls(&bench, "-p")[0], "--session-id")
        .unwrap()
        .to_string();
    let transcript = bench
        .root
        .join(format!("state/claude/projects/work/{session}.jsonl"));
    let held = fs::File::options()
        .read(true)
        .share_mode(0)
        .open(&transcript)
        .unwrap();
    bench.ok(&["continue", &id]);
    waits(&bench, &id);
    let run = &runs(&bench, &id)[0];
    assert_eq!(
        (&run["state"], &run["lost"]),
        (&"waiting".into(), &false.into()),
        "{run}"
    );
    let reason = run["reason"].as_str().unwrap();
    assert!(reason.contains("cannot be read"), "{reason}");
    assert_eq!(calls(&bench, "-p").len(), 1);
    drop(held);
    bench.ok(&["continue", &id]);
    finishes(&bench, &id);
    assert_eq!(runs(&bench, &id)[0]["resumed"], 1);
}

/// A junction in the place of the work root or of a folder below it: nothing is gone on with, removed or started
/// through it, and the session stays as it is.
fn no_session_goes_through_a_link_to_the_work() {
    let bench = Bench::new("linked-work");
    bench.hold();
    let id = bench.start("a", "1");
    building(&bench, 1);
    bench.ok(&["stop", &id]);
    bench.release();
    let dir = bench.root.join("experiments").join(&id).join("runs/a-1");
    let work = bench.root.join("state/work");
    let note = fs::read_to_string(dir.join("work.txt")).unwrap();
    let folder = work.join(note.lines().next().unwrap());
    let moved = bench.root.join("moved");
    write_render(&folder.join("view.png"));
    assert!(shows_render(&bench, &id));
    for link in [&work, folder.parent().unwrap(), &folder] {
        fs::rename(link, &moved).unwrap();
        removal::junction(link, &moved);
        assert!(!shows_render(&bench, &id), "{}", link.display());
        bench.ok(&["continue", &id]);
        waits(&bench, &id);
        let run = &runs(&bench, &id)[0];
        assert_eq!(run["lost"], false, "{run}");
        let reason = run["reason"].as_str().unwrap();
        assert!(reason.contains("is a link"), "{reason}");
        let (code, said) = bench.run(&["again", &id, "--run", "a-1"]);
        assert_eq!(code, 1, "{said}");
        assert!(
            said["error"].as_str().unwrap().contains("is a link"),
            "{said}"
        );
        assert_eq!(calls(&bench, "-p").len(), 1);
        fs::remove_dir(link).unwrap();
        fs::rename(&moved, link).unwrap();
    }
    bench.ok(&["continue", &id]);
    finishes(&bench, &id);
    assert_eq!(runs(&bench, &id)[0]["resumed"], 1);

    // Nor is a new session started through one.
    fs::rename(&work, &moved).unwrap();
    removal::junction(&work, &moved);
    let new = bench.start("a", "1");
    waits(&bench, &new);
    let run = &runs(&bench, &new)[0];
    let reason = run["reason"].as_str().unwrap();
    assert!(reason.contains("is a link"), "{reason}");
    assert_eq!(calls(&bench, "-p").len(), 2);
    fs::remove_dir(&work).unwrap();
}

fn a_cut_run_is_built_anew_when_asked() {
    let bench = Bench::new("cut-again");
    bench.hold();
    let id = bench.start("a", "1");
    building(&bench, 1);
    bench.ok(&["stop", &id]);
    // As a worker that was killed leaves it.
    let outcome = bench
        .root
        .join("experiments")
        .join(&id)
        .join("runs/a-1/outcome.json");
    fs::write(outcome, r#"{"state":"building"}"#).unwrap();
    bench.release();
    bench.ok(&["again", &id, "--run", "a-1"]);
    finishes(&bench, &id);
    assert_eq!(runs(&bench, &id)[0]["resumed"], 0);
    let builds = calls(&bench, "-p");
    assert_eq!(builds.len(), 2);
    let new = after(&builds[1], "--session-id").unwrap();
    assert_ne!(Some(new), after(&builds[0], "--session-id"));
}

fn a_locked_file_never_costs_an_again_both_sessions() {
    let bench = Bench::new("again-locked");
    let cut = || {
        bench.hold();
        let n = count(&bench.stub(), "build-") + 1;
        let id = bench.start("a", "1");
        building(&bench, n);
        bench.ok(&["stop", &id]);
        bench.release();
        let run = bench.root.join("experiments").join(&id).join("runs/a-1");
        (id, run)
    };
    let held = |file: PathBuf, share: u32| {
        let options = fs::File::options().read(true).share_mode(share).open(file);
        options.unwrap()
    };

    // The note can be read but not replaced, so the `again` cannot be put on disk: the old session stays whole.
    let (id, run) = cut();
    let note = held(run.join("session.txt"), 1);
    let (code, said) = bench.run(&["again", &id, "--run", "a-1"]);
    assert_eq!(code, 1, "{said}");
    drop(note);
    bench.ok(&["continue", &id]);
    finishes(&bench, &id);
    assert_eq!(runs(&bench, &id)[0]["resumed"], 1);
    assert_eq!(calls(&bench, "-p").len(), 2);

    // The log cannot be removed: nothing is launched beside it, and the replacement waits for it.
    let (id, run) = cut();
    let log = held(run.join("log.jsonl"), 0);
    bench.ok(&["again", &id, "--run", "a-1"]);
    waits(&bench, &id);
    let waiting = &runs(&bench, &id)[0];
    assert!(
        waiting["reason"].as_str().unwrap().contains("log.jsonl"),
        "{waiting}"
    );
    assert_eq!(calls(&bench, "-p").len(), 3);
    drop(log);
    bench.ok(&["continue", &id]);
    finishes(&bench, &id);
    assert_eq!(runs(&bench, &id)[0]["resumed"], 0);
    let builds = calls(&bench, "-p");
    assert_eq!(builds.len(), 4);
    assert!(after(&builds[3], "--session-id").is_some());

    // As a crash right after the `again` was put on disk leaves it: the next build removes the old work folder.
    let (id, run) = cut();
    let builds = calls(&bench, "-p");
    let work = Path::new(builds[4]["cwd"].as_str().unwrap());
    assert!(work.is_dir());
    fs::write(run.join("session.txt"), "none\n0\n").unwrap();
    fs::write(run.join("outcome.json"), r#"{"state":"waiting"}"#).unwrap();
    bench.ok(&["continue", &id]);
    finishes(&bench, &id);
    assert!(!work.exists());
}

fn a_cut_run_can_be_left_out_unpaid() {
    let bench = Bench::new("left-out");
    let new = bench::NewExperiment {
        title: String::new(),
        case: "box".into(),
        versions: vec!["a".into(), "b".into()],
        repeats: 2,
        parallel: 1,
        minutes: None,
        by: "test".into(),
        review: Some(bench::Reviewer::default()),
        human_first: false,
    };
    let store = bench::Store::open(&bench.root).unwrap();
    let id = store.create(&new).unwrap();
    // As sessions that were cut and cannot be gone on with: one of `a`, both of `b`.
    let cut = ["a-1", "b-1", "b-2"];
    for run in cut {
        let run = bench
            .root
            .join("experiments")
            .join(&id)
            .join("runs")
            .join(run);
        let log = r#"{"type":"assistant","message":{"model":"claude-a"}}"#;
        fs::write(run.join("log.jsonl"), log).unwrap();
        fs::write(run.join("outcome.json"), r#"{"state":"building"}"#).unwrap();
    }
    bench.hold();
    bench.ok(&["continue", &id]);
    building(&bench, 1);
    let leave_out = |run: &str| bench.run(&["leave-out", &id, "--run", run]);
    let (code, said) = leave_out("a-1");
    assert_eq!(code, 1, "{said}");
    assert!(
        said["error"].as_str().unwrap().contains("while it runs"),
        "{said}"
    );
    bench.release();
    waits(&bench, &id);
    for run in cut {
        let (code, said) = leave_out(run);
        assert_eq!(code, 0, "{said}");
    }
    let shown = bench.ok(&["show", &id]);
    assert_eq!(shown["counts"]["left-out"], 3, "{shown}");
    // The review that was asked for waits: nothing was started.
    assert_eq!(shown["status"], "stands-still", "{shown}");
    let states: Vec<_> = bench
        .states(&id)
        .into_iter()
        .map(|(state, _)| state)
        .collect();
    assert_eq!(states, ["left-out", "left-out", "done", "left-out"]);
    for args in [["again", "a-1"], ["leave-out", "a-1"]] {
        let (code, said) = bench.run(&[args[0], &id, "--run", args[1]]);
        assert_eq!(code, 1, "{said}");
        assert!(
            said["error"].as_str().unwrap().contains("holds no session"),
            "{said}"
        );
    }
    assert_eq!(count(&bench.stub(), "prompt-"), 0);
    // Another review is done alone; only `continue` does the first one.
    bench.ok(&["review", &id, "--by", "test"]);
    waits(&bench, &id);
    assert_eq!(count(&bench.stub(), "prompt-"), 3);
    bench.ok(&["continue", &id]);
    finishes(&bench, &id);
    assert_eq!(count(&bench.stub(), "prompt-"), 6);
    assert_eq!(calls(&bench, "-p").len(), 1);

    let ranking = bench.ok(&["ranking", &id])["ranking"].clone();
    let [only] = ranking.as_array().unwrap().as_slice() else {
        panic!("{ranking}");
    };
    assert_eq!(only["version"], "a", "{ranking}");
    let [run] = only["runs"].as_array().unwrap().as_slice() else {
        panic!("{ranking}");
    };
    assert_eq!(run["run"], "a-2", "{ranking}");
    assert_eq!(only["quality"], run["quality"], "{ranking}");

    // With nothing left at all, a review spends nothing and ranks nothing.
    let (id, folder) = control::created(&bench);
    let run = folder.join("runs/a-1");
    fs::write(
        run.join("log.jsonl"),
        r#"{"type":"assistant","message":{}}"#,
    )
    .unwrap();
    fs::write(run.join("outcome.json"), r#"{"state":"building"}"#).unwrap();
    bench.ok(&["leave-out", &id, "--run", "a-1"]);
    bench.ok(&["review", &id, "--by", "test"]);
    finishes(&bench, &id);
    assert_eq!(
        bench.ok(&["ranking", &id])["ranking"],
        serde_json::json!([])
    );
    assert_eq!(count(&bench.stub(), "prompt-"), 6);
}
