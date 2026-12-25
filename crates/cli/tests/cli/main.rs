//! `bbench` and its background processes, as agents use them. This program is also the stand-in for Claude Code, for
//! Codex and for Blender, so no model and no Blender runs. Each test has its own store and its own places of the "PC".
//!
//! The stand-in's build waits while `<stub>/hold` is there, so that no test depends on timing.

mod control;
mod recovery;
mod removal;
mod resume;
mod reviews;
mod stagger;

use std::ffi::c_void;
use std::fs;
use std::io::{Read, Write};
use std::os::windows::io::AsRawHandle;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use serde_json::Value;

/// Far longer than anything here takes: only a hang reaches it.
const PATIENCE: Duration = Duration::from_secs(90);

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("-p") => stand_in_claude(&args),
        Some("exec") => stand_in_codex(&args),
        Some("-b") => stand_in_blender(&args),
        Some("--shell") => stand_in_shell(&args[1..]),
        Some("--linger") => linger(Path::new(&args[1])),
        Some("--window") => stand_in_window(&args),
        Some("--remove") => removal::stand_in_removal(&args[1]),
        _ => run_tests(args.iter().find(|a| !a.starts_with('-'))),
    }
}

fn run_tests(filter: Option<&String>) {
    let here: [(&str, fn()); 10] = [
        (
            "a_mixed_benchmark_runs_each_model_in_its_own_program",
            a_mixed_benchmark_runs_each_model_in_its_own_program,
        ),
        (
            "a_usage_limit_of_one_account_does_not_hold_back_the_other",
            a_usage_limit_of_one_account_does_not_hold_back_the_other,
        ),
        (
            "the_owner_ranks_blind_and_agents_read_it_after",
            the_owner_ranks_blind_and_agents_read_it_after,
        ),
        (
            "a_blind_wait_names_no_run_and_gives_no_time",
            a_blind_wait_names_no_run_and_gives_no_time,
        ),
        (
            "a_review_is_blind_and_goes_on_after_a_halt",
            a_review_is_blind_and_goes_on_after_a_halt,
        ),
        (
            "bad_arguments_are_errors_and_change_nothing",
            bad_arguments_are_errors_and_change_nothing,
        ),
        (
            "places_are_shared_by_all_processes",
            places_are_shared_by_all_processes,
        ),
        (
            "a_worker_outlives_its_starter_and_any_process_stops_it",
            a_worker_outlives_its_starter_and_any_process_stops_it,
        ),
        (
            "wait_says_time_up_finished_or_stands_still",
            wait_says_time_up_finished_or_stands_still,
        ),
        (
            "compare_and_open_get_what_was_asked",
            compare_and_open_get_what_was_asked,
        ),
    ];
    let chosen: Vec<_> = here
        .into_iter()
        .chain(control::TESTS.iter().copied())
        .chain(recovery::TESTS.iter().copied())
        .chain(removal::TESTS.iter().copied())
        .chain(resume::TESTS.iter().copied())
        .chain(reviews::TESTS.iter().copied())
        .chain(stagger::TESTS.iter().copied())
        .filter(|(name, _)| filter.is_none_or(|f| name.contains(f.as_str())))
        .collect();
    println!("running {} tests", chosen.len());
    let running: Vec<_> = chosen
        .into_iter()
        .map(|(name, test)| (name, thread::spawn(test)))
        .collect();
    let mut failed = 0;
    for (name, test) in running {
        let ok = test.join().is_ok();
        failed += i32::from(!ok);
        println!("test {name} ... {}", if ok { "ok" } else { "FAILED" });
    }
    if failed > 0 {
        println!("test result: FAILED. {failed} failed");
        std::process::exit(101);
    }
    println!("test result: ok");
}

// The stand-ins.

fn wait_until(what: &str, mut done: impl FnMut() -> bool) {
    let end = Instant::now() + PATIENCE;
    while !done() {
        assert!(Instant::now() < end, "no {what} after {PATIENCE:?}");
        thread::sleep(Duration::from_millis(20));
    }
}

fn count(folder: &Path, start: &str) -> usize {
    fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with(start))
        .count()
}

/// Says how many of its kind run now, itself included, for as long as `work` takes.
fn counted(kind: &str, work: impl FnOnce()) {
    let stub = PathBuf::from(std::env::var_os("BENCH_STUB_DIR").unwrap());
    let id = std::process::id();
    let marker = stub.join(format!("{kind}-{id}"));
    fs::write(&marker, "").unwrap();
    let at_once = count(&stub, &format!("{kind}-"));
    // With the time: Windows gives the id of a process that ended to a later one.
    let seen = format!("seen-{kind}-{id}-{}", nanos());
    fs::write(stub.join(seen), at_once.to_string()).unwrap();
    work();
    fs::remove_file(marker).unwrap();
}

const USAGE_LIMIT: &str = concat!(
    r#"{"type":"assistant","message":{"model":"<synthetic>"},"error":"rate_limit"}"#,
    "\n",
    r#"{"type":"result","subtype":"success","is_error":true,"terminal_reason":"api_error","result":"You've hit your limit","total_cost_usd":0,"usage":{"input_tokens":0,"output_tokens":0,"cache_read_input_tokens":0,"cache_creation_input_tokens":0},"modelUsage":{}}"#,
);

const REFUSAL: &str = r#"{"type":"result","subtype":"success","is_error":true,"stop_reason":"refusal","result":"I will not score these."}"#;

fn nanos() -> u128 {
    let since = std::time::SystemTime::UNIX_EPOCH.elapsed().unwrap();
    since.as_nanos()
}

/// Keeps what a build was started with as `call-<time>-<pid>`, so that their names are in their order.
fn keep_call(stub: &Path, args: &[String]) {
    let mut prompt = String::new();
    std::io::stdin().read_to_string(&mut prompt).unwrap();
    let cwd = std::env::current_dir().unwrap();
    let call = serde_json::json!({ "args": args, "cwd": cwd, "prompt": prompt });
    let name = format!("call-{}-{}", nanos(), std::process::id());
    fs::write(stub.join(name), call.to_string()).unwrap();
}

/// What a real program keeps of a session, here under the test's state folder, beginning with `first`. One that is to
/// go on and is not there is refused with `no`.
fn keep_transcript(file: &str, goes_on: bool, no: &str, first: &Value) {
    let state = PathBuf::from(std::env::var_os("BENCH_STATE_DIR").unwrap());
    let file = state.join(file);
    if goes_on && !file.is_file() {
        eprintln!("{no}");
        std::process::exit(1);
    }
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(&file, format!("{first}\n")).unwrap();
}

/// The folder of this session's work, which a real program writes into its record of it.
fn work_folder() -> String {
    let folder = std::env::current_dir().unwrap();
    folder.to_string_lossy().into_owned()
}

/// The model `claude-limit` hits its usage limit, `claude-kaput` fails; all others deliver. With `limit-first` in the
/// stub folder the next build hits the limit at its first request, with `limit-mid` after some work, with
/// `die-first` it fails with no answer, and with `die-silent` it ends at once without a word. No build answers while
/// `hold-answer` is there.
fn stand_in_claude(args: &[String]) {
    let stub = PathBuf::from(std::env::var_os("BENCH_STUB_DIR").unwrap());
    if let Some(schema) = args.iter().position(|a| a == "--json-schema") {
        return stand_in_reviewer(args, &args[schema + 1], &stub);
    }
    if args.iter().any(|a| a == "claude-limit") {
        println!("{USAGE_LIMIT}");
        return;
    }
    if args.iter().any(|a| a == "claude-kaput") {
        println!(
            r#"{{"type":"result","subtype":"error_max_turns","is_error":true,"terminal_reason":"max_turns"}}"#
        );
        return;
    }
    keep_call(&stub, args);
    if fs::remove_file(stub.join("die-silent")).is_ok() {
        return;
    }
    let value = |name: &str| args.iter().position(|a| a == name).map(|i| &args[i + 1]);
    let resumed = value("--resume");
    let id = resumed.or_else(|| value("--session-id"));
    let id = id.cloned().unwrap_or_default();
    // The same folder written another way must still be known as it.
    let cwd = work_folder().to_uppercase().replace('\\', "/");
    keep_transcript(
        &format!("claude/projects/work/{id}.jsonl"),
        resumed.is_some(),
        &format!("No conversation found with session ID: {id}"),
        &serde_json::json!({ "type": "user", "cwd": cwd }),
    );
    let tool = format!("claude/projects/work/{id}/tool.txt");
    keep_transcript(&tool, false, "", &Value::Null);
    println!(r#"{{"type":"system","subtype":"init"}}"#);
    // Each only once.
    if fs::remove_file(stub.join("limit-first")).is_ok() {
        println!("{USAGE_LIMIT}");
        return;
    }
    let dies = fs::remove_file(stub.join("die-first")).is_ok();
    wait_until("release of the answer", || {
        !stub.join("hold-answer").exists()
    });
    if dies {
        println!(
            r#"{{"type":"result","subtype":"error_max_turns","is_error":true,"terminal_reason":"max_turns"}}"#
        );
        return;
    }
    // 80 of 100 input tokens from the cache.
    println!(
        r#"{{"type":"assistant","message":{{"id":"{}","model":"claude-a","content":[],"usage":{{"input_tokens":10,"cache_creation_input_tokens":10,"cache_read_input_tokens":80}}}}}}"#,
        nanos()
    );
    if fs::remove_file(stub.join("limit-mid")).is_ok() {
        println!(
            r#"{{"type":"result","subtype":"success","is_error":true,"terminal_reason":"api_error","result":"You've hit your limit","duration_api_ms":400,"total_cost_usd":0.2,"num_turns":2}}"#
        );
        return;
    }
    deliver(&stub);
    println!(
        r#"{{"type":"result","subtype":"success","is_error":false,"duration_api_ms":1000,"total_cost_usd":0.5,"num_turns":3}}"#
    );
}

/// What a build leaves in its folder, once it may go on.
fn deliver(stub: &Path) {
    counted("build", || {
        wait_until("release", || !stub.join("hold").exists());
        let names: Vec<String> = std::env::vars_os()
            .map(|(name, _)| name.to_string_lossy().into_owned())
            .collect();
        fs::write("env.txt", names.join("\n")).unwrap();
        fs::create_dir_all("out").unwrap();
        fs::write("out/model.blend", "BLENDER stand-in").unwrap();
        fs::write("out/model.glb", "glTF stand-in").unwrap();
    });
}

/// The end of a Codex session: 100,000 input and 10,000 output tokens.
const CODEX_END: &str = r#"{"type":"turn.completed","usage":{"input_tokens":100000,"cached_input_tokens":0,"output_tokens":10000,"reasoning_output_tokens":4000}}"#;

/// `codex exec`: the model `gpt-limit` hits its usage limit, all others deliver. A build keeps its arguments and the
/// frozen skill it found.
fn stand_in_codex(args: &[String]) {
    let stub = PathBuf::from(std::env::var_os("BENCH_STUB_DIR").unwrap());
    if args.iter().any(|a| a == "--output-schema") {
        let schema = fs::read_to_string("schema.json").unwrap();
        return stand_in_reviewer(args, &schema, &stub);
    }
    if args.iter().any(|a| a == "gpt-limit") {
        println!(
            r#"{{"type":"turn.failed","error":{{"message":"You’ve hit your usage limit."}}}}"#
        );
        return;
    }
    keep_call(&stub, args);
    let resumed = args
        .iter()
        .position(|a| a == "resume")
        .map(|i| &args[i + 1]);
    let id = resumed.cloned().unwrap_or_else(|| {
        format!(
            "00000000-0000-7000-8000-{:012x}",
            nanos() & 0xffff_ffff_ffff
        )
    });
    let cwd = format!(r"\\?\{}", work_folder());
    keep_transcript(
        &format!("codex/sessions/2026/01/01/rollout-2026-01-01T00-00-00-{id}.jsonl"),
        resumed.is_some(),
        &format!("Error: thread/resume: no rollout found for thread id {id}"),
        &serde_json::json!({ "type": "session_meta", "payload": { "id": id, "cwd": cwd } }),
    );
    println!(r#"{{"type":"thread.started","thread_id":"{id}"}}"#);
    println!(
        r#"{{"type":"item.completed","item":{{"id":"0","type":"command_execution","command":"ls","exit_code":0}}}}"#
    );
    fs::write("args.txt", args.join("\n")).unwrap();
    let skill = fs::read_to_string(".agents/skills/hub/SKILL.md").unwrap_or_default();
    fs::write("skill.txt", skill).unwrap();
    deliver(&stub);
    println!("{CODEX_END}");
}

fn copy_folder(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap().flatten() {
        let target = to.join(entry.file_name());
        if entry.path().is_dir() {
            copy_folder(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), target).unwrap();
        }
    }
}

/// Keeps what session `n` got as `blind-n/`, `prompt-n` and `args-n`, and waits while `hold-review` is there. Its
/// marks say how red the picture behind each letter is, so that a test can tell whether they came back to the right
/// run. The session in `limit-review` hits the usage limit and with `refuse` every one refuses; `bad` says how many
/// of the next answers do not fit, and with `every-other-bad` every odd session gives such an answer.
fn stand_in_reviewer(args: &[String], schema: &str, stub: &Path) {
    let mut prompt = String::new();
    std::io::stdin().read_to_string(&mut prompt).unwrap();
    let n = count(stub, "prompt-") + 1;
    fs::write(stub.join(format!("prompt-{n}")), &prompt).unwrap();
    fs::write(stub.join(format!("args-{n}")), args.join("\n")).unwrap();
    copy_folder(Path::new("."), &stub.join(format!("blind-{n}")));
    wait_until("release of the reviewer", || {
        !stub.join("hold-review").exists()
    });
    let number = |file: &str| -> usize {
        fs::read_to_string(stub.join(file)).map_or(0, |text| text.parse().unwrap())
    };
    if number("limit-review") == n {
        println!("{USAGE_LIMIT}");
        return;
    }
    if stub.join("refuse").exists() {
        println!("{REFUSAL}");
        return;
    }
    let bad = number("bad");
    let results: Vec<Value> = if stub.join("every-other-bad").exists() && n % 2 == 1 {
        Vec::new()
    } else if bad > 0 {
        fs::write(stub.join("bad"), (bad - 1).to_string()).unwrap();
        Vec::new()
    } else {
        let schema: Value = serde_json::from_str(schema).unwrap();
        schema["properties"]["results"]["items"]["properties"]["label"]["enum"]
            .as_array()
            .unwrap()
            .iter()
            .map(|label| {
                let label = label.as_str().unwrap();
                let front = prompt
                    .lines()
                    .filter_map(|line| line.strip_prefix("- ")?.split_once(": the view \"front\""))
                    .map(|(path, _)| path)
                    .find(|path| path.starts_with(&format!("{label}/")))
                    .unwrap();
                let picture = image::open(front).unwrap().to_rgb8();
                let middle = picture.get_pixel(picture.width() / 2, picture.height() / 2);
                let mark = f64::from(middle.0[0]) / 25.5;
                serde_json::json!({ "label": label, "shape": mark, "joins": mark, "materials": mark,
                                    "details": mark, "note": format!("{label}: fine") })
            })
            .collect()
    };
    let answer = serde_json::json!({ "results": results });
    if args[0] == "exec" {
        let message = serde_json::json!({ "type": "item.completed",
            "item": { "id": "0", "type": "agent_message", "text": answer.to_string() } });
        println!("{message}\n{CODEX_END}");
    } else {
        let request = serde_json::json!({ "type": "assistant", "message": { "id": n.to_string(), "model": "claude-a",
            "usage": { "input_tokens": 25, "cache_read_input_tokens": 75 } } });
        println!("{request}");
        let line = serde_json::json!({ "type": "result", "subtype": "success", "is_error": false,
            "total_cost_usd": 0.25, "structured_output": answer });
        println!("{line}");
    }
}

/// The red of the pictures of a run, so that a test can tell them apart.
fn shade(run: &str) -> u8 {
    run.bytes()
        .fold(7u8, |a, b| a.wrapping_mul(31).wrapping_add(b))
}

/// With the path of the picture after its end, as Blender writes the path of the .blend into a PNG.
fn picture(path: &Path, red: u8) {
    image::RgbImage::from_pixel(16, 16, image::Rgb([red, 0, 0]))
        .save(path)
        .unwrap();
    let mut file = fs::File::options().append(true).open(path).unwrap();
    write!(file, "{}", path.display()).unwrap();
}

/// `... -- model.blend model.glb shots case.json`, as `photograph.py` takes them.
fn stand_in_blender(args: &[String]) {
    let after = args.iter().position(|a| a == "--").unwrap();
    let [blend, _, shots, case] = &args[after + 1..] else {
        panic!("{args:?}");
    };
    let run = Path::new(blend).ancestors().nth(2).unwrap();
    let red = shade(&run.file_name().unwrap().to_string_lossy());
    let shots = Path::new(shots);
    counted("picture", || {
        let case: Value = serde_json::from_slice(&fs::read(case).unwrap()).unwrap();
        for view in case["views"].as_array().unwrap() {
            picture(
                &shots.join(format!("{}.png", view["name"].as_str().unwrap())),
                red,
            );
        }
        fs::create_dir_all(shots.join("turn")).unwrap();
        for frame in 0..36 {
            picture(&shots.join("turn").join(format!("{frame:02}.png")), red);
        }
        fs::write(
            shots.join("checks.json"),
            r#"{"triangles":12,"objects":1,"materials":1,"textures":0,"non_manifold_edges":0,"size":[1,1,1]}"#,
        )
        .unwrap();
    });
}

/// Keeps what `open` gave it, next to itself.
fn stand_in_window(args: &[String]) {
    let me = std::env::current_exe().unwrap();
    let root = std::env::var("BLENDER_BENCH_ROOT").unwrap_or_default();
    let got = serde_json::json!({ "arguments": args, "root": root });
    fs::write(me.with_extension("part"), got.to_string()).unwrap();
    fs::rename(me.with_extension("part"), me.with_extension("json")).unwrap();
}

/// Holds a lock for as long as it lives.
fn linger(lock: &Path) {
    let file = fs::File::create(lock).unwrap();
    file.lock().unwrap();
    thread::sleep(PATIENCE * 2);
}

fn is_held(lock: &Path) -> bool {
    fs::File::open(lock).is_ok_and(|file| file.try_lock_shared().is_err())
}

/// An agent's shell: waits for the gate, runs `bbench`, keeps what it said and then stays until it is killed. A
/// plain child of it stays too, to show what ends with the job.
fn stand_in_shell(args: &[String]) {
    let [gate, said, bbench @ ..] = args else {
        panic!("{args:?}");
    };
    wait_until("gate", || Path::new(gate).exists());
    let child = Path::new(said).with_extension("child");
    let mut lingering = Command::new(std::env::current_exe().unwrap())
        .arg("--linger")
        .arg(&child)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    wait_until("child that holds its lock", || is_held(&child));
    let output = Command::new(env!("CARGO_BIN_EXE_bbench"))
        .args(bbench)
        .output()
        .unwrap();
    let all = [output.stdout, output.stderr].concat();
    fs::write(format!("{said}.part"), all).unwrap();
    fs::rename(format!("{said}.part"), said).unwrap();
    lingering.wait().unwrap();
}

// A store of its own.

struct Bench {
    root: PathBuf,
}

impl Bench {
    fn new(name: &str) -> Self {
        let root = std::env::temp_dir().join(format!("bbench-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        for folder in ["versions", "blender", "stub", "state", "cases/box/refs"] {
            fs::create_dir_all(root.join(folder)).unwrap();
        }
        let case = r#"{"title":"Box","minutes":5,"views":[{"name":"front","yaw":0,"pitch":10,"reference":"refs/r.png"}]}"#;
        fs::write(root.join("cases/box/case.json"), case).unwrap();
        fs::write(root.join("cases/box/prompt.md"), "A box.").unwrap();
        picture(&root.join("cases/box/refs/r.png"), 255);
        fs::write(root.join("blender/photograph.py"), "").unwrap();
        let bench = Self { root };
        for (id, model) in [
            ("a", "claude-a"),
            ("b", "claude-b"),
            ("limit", "claude-limit"),
        ] {
            bench.ok(&[
                "version", "add", id, "--title", id, "--model", model, "--effort", "low",
                "--skills", "none",
            ]);
        }
        bench
    }

    fn stub(&self) -> PathBuf {
        self.root.join("stub")
    }

    /// Where the stand-in keeps its records of Claude's sessions.
    fn state_transcripts(&self) -> PathBuf {
        self.root.join("state/claude/projects/work")
    }

    fn hold(&self) {
        fs::write(self.stub().join("hold"), "").unwrap();
    }

    fn release(&self) {
        let _ = fs::remove_file(self.stub().join("hold"));
    }

    /// The most jobs of one kind that ran at once.
    fn most(&self, kind: &str) -> u32 {
        let start = format!("seen-{kind}-");
        fs::read_dir(self.stub())
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().starts_with(&start))
            .filter_map(|e| fs::read_to_string(e.path()).ok()?.parse().ok())
            .max()
            .unwrap_or(0)
    }

    fn set_up(&self, command: &mut Command) {
        let me = std::env::current_exe().unwrap();
        command
            .env("BLENDER_BENCH_ROOT", &self.root)
            .env("BENCH_STATE_DIR", self.root.join("state"))
            .env("BENCH_STUB_DIR", self.stub())
            .env("BENCH_CLAUDE", &me)
            .env("BENCH_CODEX", &me)
            .env("BENCH_SKILLS_REPO", self.root.join("skills-repo"))
            .env("BLENDER_EXE", &me)
            // What an agent's shell carries, and no build may get.
            .env("ANTHROPIC_BASE_URL", "http://127.0.0.1:1")
            .env("OPENCODE_SESSION_ID", "x");
    }

    /// Exit code and what it said on the stream that is used. A `bbench` that does not return is a failure: a
    /// background process that holds the pipes of its starter would make it so.
    fn run(&self, args: &[&str]) -> (i32, Value) {
        let mut command = Command::new(env!("CARGO_BIN_EXE_bbench"));
        command.args(args);
        self.set_up(&mut command);
        let (send, output) = mpsc::channel();
        thread::spawn(move || send.send(command.output().unwrap()));
        let output = output
            .recv_timeout(PATIENCE)
            .unwrap_or_else(|_| panic!("bbench {args:?} did not return"));
        let code = output.status.code().unwrap();
        let (said, silent) = if code == 1 {
            (output.stderr, output.stdout)
        } else {
            (output.stdout, output.stderr)
        };
        assert!(
            silent.is_empty(),
            "{args:?}: {}",
            String::from_utf8_lossy(&silent)
        );
        let said = serde_json::from_slice(&said)
            .unwrap_or_else(|e| panic!("{args:?}: {e}: {}", String::from_utf8_lossy(&said)));
        (code, said)
    }

    fn ok(&self, args: &[&str]) -> Value {
        let (code, said) = self.run(args);
        assert_eq!(code, 0, "{args:?}: {said}");
        said
    }

    fn start(&self, versions: &str, builds: &str) -> String {
        let args = [
            "start",
            "--case",
            "box",
            "--versions",
            versions,
            "--builds",
            builds,
            "--by",
            "test",
        ];
        self.ok(&args)["id"].as_str().unwrap().into()
    }

    fn states(&self, id: &str) -> Vec<(String, String)> {
        self.ok(&["show", id])["runs"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| {
                (
                    r["state"].as_str().unwrap().into(),
                    r["reason"].as_str().unwrap().into(),
                )
            })
            .collect()
    }
}

impl Drop for Bench {
    /// Leaves no process behind, also after a failed test.
    fn drop(&mut self) {
        self.release();
        if let Ok(store) = bench::Store::open(&self.root) {
            for experiment in store.experiments().unwrap_or_default() {
                let _ = store.stop(&experiment.id);
            }
        }
        let _ = fs::remove_dir_all(&self.root);
    }
}

// The tests.

fn bad_arguments_are_errors_and_change_nothing() {
    let bench = Bench::new("arguments");
    let start = [
        "start",
        "--case",
        "box",
        "--versions",
        "a",
        "--builds",
        "1",
        "--by",
        "test",
    ];
    let with = |from: &str, to: &str| -> Vec<String> {
        start
            .iter()
            .map(|a| if *a == from { to } else { a }.to_string())
            .collect()
    };
    let wrong: Vec<Vec<String>> = vec![
        vec![],
        vec!["fly".into()],
        vec!["list".into(), "--all".into(), "1".into()],
        start[..7].iter().map(|a| a.to_string()).collect(),
        with("box", "none"),
        with("a", "nobody"),
        with("a", "a,a"),
        with("1", "6"),
        with("--by", "--bye"),
        start
            .iter()
            .chain(&["--human", "never"])
            .map(|a| a.to_string())
            .collect(),
        vec!["show".into(), "nothing".into()],
        vec!["stop".into()],
        vec!["limit".into(), "9".into()],
        [
            "case",
            "add",
            "box",
            "--title",
            "t",
            "--minutes",
            "1",
            "--prompt",
        ]
        .iter()
        .map(|a| a.to_string())
        .chain([bench.root.join("cases/box/prompt.md").display().to_string()])
        .collect(),
        [
            "version", "add", "a", "--title", "t", "--model", "m", "--effort", "low", "--skills",
            "none",
        ]
        .iter()
        .map(|a| a.to_string())
        .collect(),
        [
            "version", "add", "x", "--title", "t", "--model", "opus", "--effort", "low",
            "--skills", "none",
        ]
        .iter()
        .map(|a| a.to_string())
        .collect(),
        start
            .iter()
            .chain(&["--reviewer", "o3"])
            .map(|a| a.to_string())
            .collect(),
    ];
    for args in &wrong {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        let (code, said) = bench.run(&args);
        assert_eq!(code, 1, "{args:?}: {said}");
        assert!(said["error"].is_string(), "{args:?}: {said}");
    }
    assert!(!bench.root.join("experiments").exists());
    let plan = bench.ok(&[
        "plan",
        "--case",
        "box",
        "--versions",
        "a,b",
        "--builds",
        "5",
        "--parallel",
        "3",
    ]);
    assert_eq!(plan["builds"], 10);
    assert_eq!(plan["longest_minutes"], 4 * 5);
    assert!(!bench.root.join("experiments").exists());

    // A new case is copied in, with its pictures.
    let source = bench
        .root
        .join("cases/box/refs/r.png")
        .display()
        .to_string();
    let added = bench.ok(&[
        "case",
        "add",
        "ball",
        "--title",
        "Ball",
        "--minutes",
        "2",
        "--prompt",
        &bench.root.join("cases/box/prompt.md").display().to_string(),
        "--view",
        &format!("side:90:0:{source}"),
        "--ref",
        &source,
    ]);
    assert_eq!(added["case"]["views"][0]["yaw"], 90.0);
    assert!(bench.root.join("cases/ball/refs/r.png").is_file());
}

fn places_are_shared_by_all_processes() {
    let bench = Bench::new("places");
    bench.ok(&["limit", "2"]);
    bench.hold();
    // Two benchmarks with two builds at once each: four builders for two places.
    let first = bench.start("a,b", "2");
    let second = bench.start("a,b", "2");
    assert_ne!(first, second);
    let waiting = |id: &str| {
        bench
            .states(id)
            .iter()
            .filter(|(state, reason)| state == "waiting" && reason == "Waits for a free place")
            .count()
    };
    wait_until("two builds and two builders that wait", || {
        count(&bench.stub(), "build-") == 2 && waiting(&first) + waiting(&second) == 2
    });
    assert_eq!(bench.ok(&["limit"])["in_use"], 2);
    // A run that waits has no clock yet.
    let shown = bench.ok(&["show", &first]);
    let started = shown["runs"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|r| !r["started"].is_null())
        .count();
    assert_eq!(
        started,
        bench
            .states(&first)
            .iter()
            .filter(|s| s.0 == "building")
            .count()
    );
    bench.release();
    for id in [&first, &second] {
        let (code, said) = bench.run(&["wait", id]);
        assert_eq!((code, &said["result"]), (0, &"finished".into()), "{said}");
        assert_eq!(said["counts"]["done"], 4, "{said}");
    }
    assert_eq!(bench.most("build"), 2);
    assert_eq!(bench.most("picture"), 1);
    assert_eq!(bench.ok(&["limit"])["in_use"], 0);
}

#[repr(C)]
#[derive(Default)]
struct Limits {
    times: [i64; 2],
    flags: u32,
    rest: [usize; 2],
    active: u32,
    affinity: usize,
    classes: [u32; 2],
    io: [u64; 6],
    memory: [usize; 4],
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn CreateJobObjectW(attributes: *const c_void, name: *const u16) -> *mut c_void;
    fn SetInformationJobObject(
        job: *mut c_void,
        class: i32,
        info: *const c_void,
        length: u32,
    ) -> i32;
    fn AssignProcessToJobObject(job: *mut c_void, process: *mut c_void) -> i32;
    fn TerminateJobObject(job: *mut c_void, exit_code: u32) -> i32;
    fn CloseHandle(handle: *mut c_void) -> i32;
}

/// Ends the job that the child is in, and all that is in it: what an agent's shell tool does to its commands.
struct Job(*mut c_void);

impl Job {
    /// Kill on close, and no breakaway.
    fn around(child: &Child) -> Self {
        let limits = Limits {
            flags: 0x2000,
            ..Limits::default()
        };
        // SAFETY: `limits` has the layout of JOBOBJECT_EXTENDED_LIMIT_INFORMATION; the handles are open.
        unsafe {
            let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
            assert!(!job.is_null());
            let size = size_of::<Limits>() as u32;
            assert_ne!(
                SetInformationJobObject(job, 9, (&raw const limits).cast(), size),
                0
            );
            assert_ne!(AssignProcessToJobObject(job, child.as_raw_handle()), 0);
            Self(job)
        }
    }

    fn end(self) {
        // SAFETY: the handle is ours and is closed once.
        unsafe {
            assert_ne!(TerminateJobObject(self.0, 1), 0);
            CloseHandle(self.0);
        }
    }
}

fn a_worker_outlives_its_starter_and_any_process_stops_it() {
    let bench = Bench::new("stop");
    bench.ok(&["limit", "1"]);
    bench.hold();

    // Started from a shell in a job that is then ended.
    let gate = bench.root.join("gate");
    let said = bench.root.join("said.json");
    let mut shell = Command::new(std::env::current_exe().unwrap());
    shell
        .arg("--shell")
        .args([&gate, &said])
        .args([
            "start",
            "--case",
            "box",
            "--versions",
            "a",
            "--builds",
            "2",
            "--by",
            "test",
        ])
        .stdin(Stdio::null());
    bench.set_up(&mut shell);
    let mut shell = shell.spawn().unwrap();
    let job = Job::around(&shell);
    fs::File::create(&gate).unwrap().flush().unwrap();
    wait_until("answer of the shell", || said.exists());
    let answer: Value = serde_json::from_slice(&fs::read(&said).unwrap()).unwrap();
    let id = answer["id"].as_str().expect("an id").to_string();
    wait_until("build", || count(&bench.stub(), "build-") == 1);
    let child = said.with_extension("child");
    assert!(is_held(&child));
    job.end();
    shell.wait().unwrap();
    wait_until("end of the shell's plain child", || !is_held(&child));

    let store = bench::Store::open(&bench.root).unwrap();
    assert!(store.is_running(&id), "the worker died with its starter");
    // Starting what runs is no error and no second worker.
    assert_eq!(bench.ok(&["continue", &id])["running"], true);

    // A second benchmark waits for the only place, and stops while it waits.
    let second = bench.start("b", "1");
    wait_until("second that waits", || {
        bench.states(&second)[0].1 == "Waits for a free place"
    });
    let stopped = bench.ok(&["stop", &second]);
    assert_eq!(stopped["status"], "stopped", "{stopped}");
    assert_eq!(stopped["running"], false);
    assert_eq!(
        bench.states(&second),
        [("waiting".into(), "Stopped".into())]
    );
    assert!(store.is_running(&id), "the other one was disturbed");

    let stopped = bench.ok(&["stop", &id]);
    assert_eq!(stopped["status"], "stopped", "{stopped}");
    assert!(!store.is_running(&id));
    assert!(
        bench
            .states(&id)
            .iter()
            .all(|(state, _)| state == "waiting")
    );
    assert_eq!(bench.ok(&["limit"])["in_use"], 0);
    let (code, waited) = bench.run(&["wait", &id]);
    assert_eq!(
        (code, &waited["status"]),
        (3, &"stopped".into()),
        "{waited}"
    );
    // Nothing at work is no error.
    bench.ok(&["stop", &id]);

    bench.release();
    bench.ok(&["continue", &id]);
    let (code, said) = bench.run(&["wait", &id]);
    assert_eq!((code, &said["result"]), (0, &"finished".into()), "{said}");
}

fn wait_says_time_up_finished_or_stands_still() {
    let bench = Bench::new("wait");
    bench.hold();
    let id = bench.start("a", "1");
    let (code, said) = bench.run(&["wait", &id, "--minutes", "0"]);
    assert_eq!((code, &said["result"]), (4, &"time-up".into()), "{said}");
    assert_eq!(said["status"], "running");
    bench.release();
    let (code, said) = bench.run(&["wait", &id]);
    assert_eq!((code, &said["result"]), (0, &"finished".into()), "{said}");

    // The build got what the caller may set, and nothing of an agent's shell.
    let shown = bench.ok(&["show", &id]);
    let run = &shown["runs"][0];
    assert_eq!(run["cost_usd"], 0.5);
    assert_eq!(shown["versions"][0]["averages"]["done"], 1);
    let work = Path::new(run["dir"].as_str().unwrap()).join("work");
    let names = fs::read_to_string(work.join("env.txt")).unwrap();
    assert!(names.lines().any(|n| n == "BENCH_STUB_DIR"), "{names}");
    assert!(
        !names
            .lines()
            .any(|n| n.starts_with("ANTHROPIC") || n.starts_with("OPENCODE")),
        "{names}"
    );

    let id = bench.start("limit", "2");
    let (code, said) = bench.run(&["wait", &id]);
    assert_eq!(
        (code, &said["result"]),
        (3, &"stands-still".into()),
        "{said}"
    );
    assert_eq!(said["reason"], "Claude Code: You've hit your limit");
    assert_eq!(said["counts"]["waiting"], 2);
}

fn compare_and_open_get_what_was_asked() {
    let bench = Bench::new("compare");
    let id = bench.start("a,b", "1");
    assert_eq!(bench.run(&["wait", &id]).0, 0);
    let out = bench.root.join("out.png");
    let out_text = out.display().to_string();
    let said = bench.ok(&[
        "compare", &id, "--view", "front", "--runs", "b-1,a-1", "--out", &out_text,
    ]);
    let pictures: Vec<_> = said["pictures"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["run"].as_str().unwrap_or("reference"))
        .collect();
    assert_eq!(pictures, ["reference", "b-1", "a-1"]);
    // The middle of each square, left to right.
    let all = image::open(&out).unwrap().to_rgb8();
    assert_eq!((all.width(), all.height()), (3 * 512 + 2 * 8, 512));
    let red = |column: u32| all.get_pixel(column * 520 + 256, 256).0[0];
    assert_eq!([red(0), red(1), red(2)], [255, shade("b-1"), shade("a-1")]);
    let said = bench.ok(&["compare", &id, "--turn", "90", "--out", &out_text]);
    assert_eq!(said["turn"], 90);
    assert_eq!(said["pictures"].as_array().unwrap().len(), 2);
    assert_eq!(
        bench
            .run(&["compare", &id, "--view", "top", "--out", &out_text])
            .0,
        1
    );

    // `open` starts the window that lies next to it; here this program, which only keeps what it got.
    let folder = bench.root.join("bin");
    fs::create_dir_all(&folder).unwrap();
    fs::copy(env!("CARGO_BIN_EXE_bbench"), folder.join("bbench.exe")).unwrap();
    fs::copy(
        std::env::current_exe().unwrap(),
        folder.join("blender-bench.exe"),
    )
    .unwrap();
    let mut command = Command::new(folder.join("bbench.exe"));
    command.args(["open", &id, "--screen", "compare"]);
    bench.set_up(&mut command);
    let output = command.output().unwrap();
    let said: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(
        said["arguments"],
        serde_json::json!(["--window", "--benchmark", id, "--screen", "compare"])
    );
    assert!(said["pid"].as_u64().is_some(), "{said}");
    let got = folder.join("blender-bench.json");
    wait_until("window", || got.exists());
    let got: Value = serde_json::from_slice(&fs::read(&got).unwrap()).unwrap();
    assert_eq!(got["arguments"], said["arguments"]);
    assert_eq!(got["root"], bench.root.display().to_string());
}

/// Every file under `folder`, with its path from there.
fn files(folder: &Path, from: &Path, all: &mut Vec<(String, Vec<u8>)>) {
    for entry in fs::read_dir(folder).unwrap().flatten() {
        if entry.path().is_dir() {
            files(&entry.path(), from, all);
        } else {
            let name = entry
                .path()
                .strip_prefix(from)
                .unwrap()
                .display()
                .to_string();
            all.push((name.replace('\\', "/"), fs::read(entry.path()).unwrap()));
        }
    }
}

fn a_review_is_blind_and_goes_on_after_a_halt() {
    let bench = Bench::new("review");
    for (id, model, title) in [
        ("zebra", "claude-zebra-9", "Quokka"),
        ("kaput", "claude-kaput", "Kaput"),
    ] {
        bench.ok(&[
            "version", "add", id, "--title", title, "--model", model, "--effort", "low",
            "--skills", "none",
        ]);
    }
    picture(&bench.root.join("cases/box/refs/detail.png"), 9);
    let asked = [
        "--case",
        "box",
        "--versions",
        "zebra,a,kaput",
        "--builds",
        "2",
        "--reviewer",
        "claude-zebra-9:low",
    ];
    let plan = bench.ok(&[&["plan"][..], &asked].concat());
    assert_eq!(plan["review_sessions"], 3, "{plan}");
    assert_eq!(plan["review_sessions_most"], 6, "{plan}");
    // Its model is one of the compared ones, and they differ.
    assert!(plan["warning"].is_string(), "{plan}");

    // The second session hits the limit: the first pass stays.
    fs::write(bench.stub().join("limit-review"), "2").unwrap();
    let started = bench.ok(&[&["start", "--by", "test"][..], &asked].concat());
    let id = started["id"].as_str().unwrap().to_string();
    let (code, said) = bench.run(&["wait", &id]);
    assert_eq!(
        (code, &said["result"]),
        (3, &"stands-still".into()),
        "{said}"
    );
    assert_eq!(said["reason"], "Claude Code: You've hit your limit");
    assert_eq!(said["reviews"][0]["passes"], 1, "{said}");
    assert_eq!(said["reviews"][0]["state"], "waiting");
    assert_eq!(bench.run(&["ranking", &id]).0, 1);
    let folder = bench.root.join("experiments").join(&id).join("reviews");
    let first = fs::read(folder.join("review-1/pass-1.json")).unwrap();

    // The next answer does not fit, once; then it does.
    fs::write(bench.stub().join("bad"), "1").unwrap();
    bench.ok(&["continue", &id]);
    let (code, said) = bench.run(&["wait", &id]);
    assert_eq!((code, &said["result"]), (0, &"finished".into()), "{said}");
    assert_eq!(count(&bench.stub(), "prompt-"), 5);
    assert_eq!(
        fs::read(folder.join("review-1/pass-1.json")).unwrap(),
        first
    );

    let shown = bench.ok(&["show", &id]);
    let review = &shown["reviews"][0];
    assert_eq!(
        (&review["state"], &review["passes"]),
        (&"done".into(), &3.into())
    );
    assert_eq!(review["cost_usd"], 1.0);
    assert_eq!(review["cached"], 0.75);
    // The failed runs are not reviewed; each mark came back to the run behind its letter.
    let scores = review["scores"].as_array().unwrap();
    assert_eq!(scores.len(), 4, "{review}");
    for score in scores {
        let run = score["run"].as_str().unwrap();
        let expected = f64::from(shade(run)) / 2.55;
        let quality = score["quality"].as_f64().unwrap();
        assert!(
            (quality - expected).abs() < 2.0,
            "{run}: {quality}, not {expected}"
        );
        assert_eq!(score["notes"].as_array().unwrap().len(), 3);
    }

    // Nothing that a session got says whose a result is.
    let banned = [
        "zebra",
        "quokka",
        "kaput",
        "claude",
        "bbench",
        "experiments",
        "shots",
    ];
    for n in 1..=5 {
        let mut got = Vec::new();
        let blind = bench.stub().join(format!("blind-{n}"));
        files(&blind, &blind, &mut got);
        assert_eq!(
            got.len(),
            2 + 4 * 5,
            "reference, detail, and a view and 4 turns each"
        );
        got.push((
            "prompt".into(),
            fs::read(bench.stub().join(format!("prompt-{n}"))).unwrap(),
        ));
        for (name, bytes) in got {
            let text = format!("{name}\n{}", String::from_utf8_lossy(&bytes)).to_lowercase();
            for word in banned {
                assert!(!text.contains(word), "{name} holds \"{word}\"");
            }
        }
        let args = fs::read_to_string(bench.stub().join(format!("args-{n}"))).unwrap();
        assert!(args.contains("--restricted\n--tools\nRead\n"), "{args}");
        assert!(!args.contains("bypassPermissions"), "{args}");
    }

    let ranked = bench.ok(&["ranking", &id, "--quality", "100"]);
    assert_eq!(ranked["review"], "review-1");
    assert!(ranked["warning"].is_string(), "{ranked}");
    let ranking = ranked["ranking"].as_array().unwrap();
    assert_eq!(ranking.len(), 3);
    assert_eq!(ranking[2]["version"], "kaput");
    assert_eq!(ranking[2]["score"], 0.0);
    assert_eq!(ranking[2]["runs"][0]["failed"], true);

    // A second review leaves the first as it is; two answers that do not fit make it wait.
    fs::write(bench.stub().join("bad"), "2").unwrap();
    let asked = bench.ok(&["review", &id, "--by", "test"]);
    assert_eq!(asked["review"], "review-2");
    assert_eq!(asked["reviewer"]["model"], "claude-fable-5-2");
    assert_eq!(asked["warning"], Value::Null);
    let (code, said) = bench.run(&["wait", &id]);
    assert_eq!(
        (code, &said["result"]),
        (3, &"stands-still".into()),
        "{said}"
    );
    assert!(
        said["reason"].as_str().unwrap().contains("does not fit"),
        "{said}"
    );
    assert_eq!(bench.ok(&["ranking", &id])["review"], "review-1");
    bench.ok(&["continue", &id]);
    assert_eq!(bench.run(&["wait", &id]).0, 0);
    assert_eq!(bench.ok(&["ranking", &id])["review"], "review-2");
    assert_eq!(
        bench.ok(&["show", &id])["reviews"][0]["scores"],
        review["scores"]
    );
}

/// The pictures a prompt lists, in its order.
fn listed(prompt: &str) -> Vec<String> {
    prompt
        .lines()
        .filter_map(|line| line.strip_prefix("- "))
        .map(|line| line.split(':').next().unwrap_or_default().to_string())
        .filter(|path| path.ends_with(".jpg"))
        .collect()
}

fn a_mixed_benchmark_runs_each_model_in_its_own_program() {
    let bench = Bench::new("mixed");
    let skill = bench.root.join("skills-repo/skills/hub");
    fs::create_dir_all(&skill).unwrap();
    fs::write(skill.join("SKILL.md"), "The frozen hub.").unwrap();
    fs::create_dir_all(bench.root.join("skills-repo/agents")).unwrap();
    fs::write(
        bench.root.join("skills-repo/agents/blender.md"),
        "---\nmode: all\n---\nYou build in Blender.",
    )
    .unwrap();
    // A comma would split the name on Codex's command line.
    picture(&bench.root.join("cases/box/refs/lid,top.png"), 9);
    for (id, model, title, skills) in [
        ("zebra", "gpt-6.3-astra", "Quokka", "working-copy"),
        ("kaput", "gpt-9", "Kaput", "none"),
    ] {
        bench.ok(&[
            "version", "add", id, "--title", title, "--model", model, "--effort", "high",
            "--skills", skills,
        ]);
    }

    let models = bench.ok(&["models"]);
    assert_eq!(models["models"][4]["id"], "gpt-6.3-astra", "{models}");
    assert_eq!(models["models"][4]["provider"], "Codex");
    assert_eq!(models["models"][4]["efforts"][4], "max");
    let reviewers = bench.ok(&["reviewers"]);
    assert_eq!(reviewers["reviewers"].as_array().unwrap().len(), 8);
    assert_eq!(reviewers["reviewers"][0]["default"], true);

    let asked = [
        "--case",
        "box",
        "--versions",
        "zebra,a,kaput",
        "--builds",
        "1",
        "--reviewer",
        "gpt-6.2-sol:low",
    ];
    let plan = bench.ok(&[&["plan"][..], &asked].concat());
    assert_eq!(
        plan["spends"],
        serde_json::json!([
            { "account": "Claude allowance", "builds": 1, "review_sessions": 0, "review_sessions_most": 0 },
            { "account": "ChatGPT plan", "builds": 2, "review_sessions": 3, "review_sessions_most": 6 },
        ])
    );
    let started = bench.ok(&[&["start", "--by", "test"][..], &asked].concat());
    let id = started["id"].as_str().unwrap().to_string();
    let (code, said) = bench.run(&["wait", &id]);
    assert_eq!((code, &said["result"]), (0, &"finished".into()), "{said}");

    let shown = bench.ok(&["show", &id]);
    let run = |name: &str| {
        let runs = shown["runs"].as_array().unwrap();
        runs.iter().find(|r| r["id"] == name).unwrap().clone()
    };
    // At the list price of its tokens; none for a model without one, which is not free.
    let cost = run("zebra-1")["cost_usd"].as_f64().unwrap();
    assert!((cost - 1.2).abs() < 1e-9, "{cost}");
    assert_eq!(run("a-1")["cost_usd"], 0.5);
    assert_eq!(run("kaput-1")["cost_usd"], Value::Null);

    // The frozen skill and agent prompt, the isolating options, and nothing of them kept with the scripts.
    let work = Path::new(run("zebra-1")["dir"].as_str().unwrap()).join("work");
    let text = |name: &str| fs::read_to_string(work.join(name)).unwrap();
    assert_eq!(text("skill.txt"), "The frozen hub.");
    assert!(!work.join(".agents").exists());
    let args = format!("\n{}\n", text("args.txt"));
    for option in [
        "exec\n--json\n--model\ngpt-6.3-astra\n--effort\nhigh",
        "--ignore-user-config",
        "--ignore-rules",
        "--strict-config",
        "--web-search\ndisabled",
        "--no-subagents",
        "--no-read-memories",
        "-c\nproject_doc_max_bytes=0",
        "-c\nproject_root_markers=[]",
        "-c\nskills.bundled.enabled=false",
        "-c\nagents.enabled=false",
        "-c\ntools.experimental_request_user_input.enabled=false",
        "--disable\napps",
        "--disable\nplugins",
        "--disable\nhooks",
        "--disable\nmemories",
        "--disable\nimage_generation",
        "--disable\nbrowser_use",
        "--disable\ncomputer_use",
        "--dangerously-bypass-approvals-and-sandbox",
        "-c\ndeveloper_instructions=\"You build in Blender.\"",
    ] {
        assert!(args.contains(&format!("\n{option}\n")), "{option}: {args}");
    }
    assert!(!args.contains("shell_tool"), "{args}");
    // A build's session is kept, to be gone on with.
    assert!(!args.contains("--ephemeral"), "{args}");

    let review = &shown["reviews"][0];
    assert_eq!(review["state"], "done", "{review}");
    let cost = review["cost_usd"].as_f64().unwrap();
    assert!((cost - 0.9).abs() < 1e-9, "{cost}");
    let scores = review["scores"].as_array().unwrap();
    assert_eq!(scores.len(), 3, "{review}");
    for score in scores {
        let run = score["run"].as_str().unwrap();
        let expected = f64::from(shade(run)) / 2.55;
        let quality = score["quality"].as_f64().unwrap();
        assert!(
            (quality - expected).abs() < 2.0,
            "{run}: {quality}, not {expected}"
        );
    }

    // Blind: no shell and no way to open a file, the pictures attached as listed, and nothing names a version.
    for n in 1..=3 {
        let prompt = fs::read_to_string(bench.stub().join(format!("prompt-{n}"))).unwrap();
        let args = fs::read_to_string(bench.stub().join(format!("args-{n}"))).unwrap();
        for option in [
            "--ephemeral",
            "--sandbox\nread-only",
            "--disable\nshell_tool",
            "--disable\nunified_exec",
            "--disable\nview_image",
            "--output-schema\nschema.json",
        ] {
            assert!(args.contains(option), "{option}: {args}");
        }
        assert!(!args.contains("bypass"), "{args}");
        let attached: Vec<&str> = args
            .lines()
            .filter_map(|a| a.strip_prefix("--image="))
            .collect();
        assert_eq!(attached, listed(&prompt), "{prompt}");
        assert!(prompt.contains(": \"lid,top.png\""), "{prompt}");
        assert!(!attached.iter().any(|path| path.contains(',')), "{args}");
        assert!(
            prompt.contains("attached") && !prompt.contains("Read tool"),
            "{prompt}"
        );
        let mut got = Vec::new();
        let blind = bench.stub().join(format!("blind-{n}"));
        files(&blind, &blind, &mut got);
        assert_eq!(got.len(), attached.len() + 1, "the pictures and the schema");
        got.push(("prompt".into(), prompt.into_bytes()));
        got.push(("args".into(), args.into_bytes()));
        for (name, bytes) in got {
            let text = format!("{name}\n{}", String::from_utf8_lossy(&bytes)).to_lowercase();
            for word in [
                "zebra",
                "quokka",
                "kaput",
                "astra",
                "gpt-9",
                "claude",
                "experiments",
                "shots",
            ] {
                assert!(!text.contains(word), "{name} holds \"{word}\"");
            }
        }
    }
}

fn a_usage_limit_of_one_account_does_not_hold_back_the_other() {
    let bench = Bench::new("limits");
    bench.ok(&[
        "version",
        "add",
        "spent",
        "--title",
        "t",
        "--model",
        "gpt-limit",
        "--effort",
        "low",
        "--skills",
        "none",
    ]);
    // One at a time: spent-1, a-1, spent-2, a-2.
    let started = bench.ok(&[
        "start",
        "--by",
        "test",
        "--case",
        "box",
        "--versions",
        "spent,a",
        "--builds",
        "2",
        "--parallel",
        "1",
    ]);
    let id = started["id"].as_str().unwrap();
    let (code, said) = bench.run(&["wait", id]);
    assert_eq!(
        (code, &said["result"]),
        (3, &"stands-still".into()),
        "{said}"
    );
    assert_eq!(said["reason"], "Codex: You’ve hit your usage limit.");
    let states = bench.states(id);
    let of = |state: &str, reason: &str| (state.to_string(), reason.to_string());
    // By version, then number: the two of `spent` wait, the second untried, and both of `a` are done.
    let mut sorted = states.clone();
    sorted.sort();
    assert_eq!(
        sorted,
        [
            of("done", ""),
            of("done", ""),
            of("waiting", ""),
            of("waiting", "Codex: You’ve hit your usage limit."),
        ],
        "{states:?}"
    );
}

/// The window shows agents, not versions, with their times: a time or a state of one run would tell which is which.
fn a_blind_wait_names_no_run_and_gives_no_time() {
    let bench = Bench::new("blind-wait");
    let tells_nothing = |said: &Value| {
        assert_eq!(said.get("runs"), None, "{said}");
        let said = said.to_string();
        for of_a_run in ["a-1", "b-1", "elapsed_seconds"] {
            assert!(!said.contains(of_a_run), "{of_a_run}: {said}");
        }
    };
    bench.hold();
    let started = bench.ok(&[
        "start",
        "--by",
        "test",
        "--case",
        "box",
        "--versions",
        "a,b",
        "--builds",
        "1",
        "--human",
        "first",
    ]);
    let id = started["id"].as_str().unwrap().to_string();
    let look = || bench.run(&["wait", &id, "--minutes", "0"]);
    wait_until("both builds", || look().1["counts"]["building"] == 2);
    let (code, said) = look();
    assert_eq!(
        (code, &said["result"], &said["running"]),
        (4, &"time-up".into(), &true.into()),
        "{said}"
    );
    tells_nothing(&said);

    bench.release();
    let (code, said) = bench.run(&["wait", &id]);
    assert_eq!((code, &said["counts"]["done"]), (5, &2.into()), "{said}");
    tells_nothing(&said);

    // Once the names show, it is as ever.
    bench::Store::open(&bench.root)
        .unwrap()
        .skip_ranking(&id)
        .unwrap();
    let said = bench.ok(&["wait", &id]);
    assert_eq!(
        (&said["runs"][0]["id"], &said["runs"][1]["id"]),
        (&"a-1".into(), &"b-1".into()),
        "{said}"
    );
    assert!(said["runs"][0].get("elapsed_seconds").is_some(), "{said}");

    // Why it stands still can name the file that failed, and so its run.
    let new = bench::NewExperiment {
        title: String::new(),
        case: "box".into(),
        versions: vec!["a".into()],
        repeats: 1,
        parallel: 1,
        minutes: None,
        by: "test".into(),
        review: None,
        human_first: true,
    };
    let id = bench::Store::open(&bench.root)
        .unwrap()
        .create(&new)
        .unwrap();
    let run = bench.root.join("experiments").join(&id).join("runs/a-1");
    let reason = format!("{}: Access is denied.", run.join("log.jsonl").display());
    let outcome = serde_json::json!({ "state": "waiting", "reason": reason });
    fs::write(run.join("outcome.json"), outcome.to_string()).unwrap();
    let (code, said) = bench.run(&["wait", &id]);
    assert_eq!(
        (code, &said["result"]),
        (3, &"stands-still".into()),
        "{said}"
    );
    assert_ne!(said["reason"], "", "{said}");
    tells_nothing(&said);
    tells_nothing(&bench.ok(&["list"]));
}

/// The test writes the ranking and notes through the store, as the owner's window does.
fn the_owner_ranks_blind_and_agents_read_it_after() {
    let bench = Bench::new("owner");
    let store = bench::Store::open(&bench.root).unwrap();
    let asked = [
        "start",
        "--by",
        "test",
        "--case",
        "box",
        "--versions",
        "a,b",
        "--builds",
        "1",
    ];
    let blind = ["--human", "first", "--reviewer", "claude-fable-5-2"];
    let started = bench.ok(&[&asked[..], &blind].concat());
    assert_eq!(started["human_first"], true, "{started}");
    let id = started["id"].as_str().unwrap().to_string();

    // Built, photographed and reviewed: only the owner is awaited, and no process is left.
    let (code, said) = bench.run(&["wait", &id]);
    assert_eq!(
        (code, &said["result"]),
        (5, &"waits-for-owner".into()),
        "{said}"
    );
    assert_eq!(said["status"], "waits-for-owner");
    assert_eq!(said["human"], "waiting");
    assert_eq!(said["running"], false);
    assert_eq!(said["reviews"][0]["state"], "done");
    assert_eq!(bench.ok(&["list"])["experiments"][0]["human"], "waiting");

    // Nothing says who is ahead.
    let shown = bench.ok(&["show", &id]);
    assert_eq!(shown["reviews"][0]["scores"], serde_json::json!([]));
    assert!(shown["note"].is_string(), "{shown}");
    // Listed as ever, not in the mixed order they were built in.
    assert_eq!(
        (&shown["runs"][0]["id"], &shown["runs"][1]["id"]),
        (&"a-1".into(), &"b-1".into())
    );
    for command in ["ranking", "notes"] {
        let (code, said) = bench.run(&[command, &id]);
        assert_eq!(code, 1, "{said}");
        assert!(
            said["error"].as_str().unwrap().contains("blind ranking"),
            "{said}"
        );
    }

    // A draft is saved as the owner types: still hidden.
    let mut judgement = store.judge(&id).unwrap();
    let grade = |run: &str, grade| bench::Grade {
        run: run.into(),
        grade,
    };
    judgement.grades = vec![grade("b-1", 9)];
    judgement.overall = "The lid decides".into();
    judgement.runs = vec![bench::RunNote {
        run: "a-1".into(),
        better: String::new(),
        worse: "No lid".into(),
    }];
    judgement.versions = vec![bench::VersionNote {
        version: "b".into(),
        better: "Clean joins".into(),
        worse: String::new(),
    }];
    let mut judgement = store.save_judgement(&id, &judgement).unwrap();
    assert_eq!(bench.run(&["notes", &id]).0, 1);
    judgement.grades.push(grade("a-1", 4));

    store.submit_ranking(&id, &judgement).unwrap();
    assert_eq!(bench.run(&["wait", &id]).0, 0);
    bench.ok(&["ranking", &id]);
    let shown = bench.ok(&["show", &id]);
    assert_eq!(
        (&shown["human"], &shown["has_notes"], &shown["note"]),
        (&"ranked".into(), &true.into(), &Value::Null),
        "{shown}"
    );
    assert_eq!(shown["reviews"][0]["scores"].as_array().unwrap().len(), 2);
    // `show` says that there are notes, not what is in them.
    assert!(!shown.to_string().contains("No lid"), "{shown}");
    let notes = bench.ok(&["notes", &id]);
    assert_eq!(notes["blind"], true, "{notes}");
    assert_eq!(
        notes["ranking"][0],
        serde_json::json!({ "place": 1, "version": "b", "title": "b", "wins": 100.0, "mean_grade": 9.0 })
    );
    assert_eq!(notes["order"], serde_json::json!([["b-1"], ["a-1"]]));
    for letter in notes["letters"].as_array().unwrap() {
        let grade = if letter["run"] == "b-1" { 9 } else { 4 };
        assert_eq!(letter["grade"], grade, "{notes}");
    }
    assert_eq!(notes["overall"], "The lid decides");
    assert_eq!(notes["runs"][0]["worse"], "No lid");
    assert_eq!(notes["runs"][0]["version"], "a");
    assert_eq!(notes["versions"][0]["better"], "Clean joins");
    assert_eq!(notes["letters"].as_array().unwrap().len(), 2);

    // `later`, the default: notes are read without a ranking, drafted grades are not.
    let id = bench.start("a,b", "1");
    assert_eq!(bench.run(&["wait", &id]).0, 0);
    assert_eq!(bench.ok(&["show", &id])["human"], "none");
    let mut judgement = store.judge(&id).unwrap();
    judgement.grades = vec![grade("a-1", 6)];
    judgement.overall = "Later".into();
    store.save_judgement(&id, &judgement).unwrap();
    let notes = bench.ok(&["notes", &id]);
    assert_eq!(
        (&notes["human"], &notes["overall"]),
        (&"draft".into(), &"Later".into()),
        "{notes}"
    );
    assert_eq!(
        (&notes["order"], &notes["ranking"]),
        (&serde_json::json!([]), &serde_json::json!([]))
    );
    let letters = notes["letters"].as_array().unwrap();
    assert!(letters.iter().all(|l| l["grade"].is_null()), "{notes}");
}
