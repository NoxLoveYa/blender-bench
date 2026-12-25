//! Makes an experiment: a frozen copy of the case and of each version's skills.

use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::files::{at, copy_dir, entries, is_link, patiently, write_json, write_text};
use crate::letters::shuffled;
use crate::places::state_dir;
use crate::store::{self, ExperimentFile, check_id};
use crate::{
    Case, Experiment, MOST_MINUTES, NewExperiment, Outcome, Result, ReviewState, SkillCommit,
    Skills, Store, Version,
};
use crate::{process, prompt, reviews};

const SKILLS_REPO: &str = r"D:\Project\blender-dev-agents";

const VARIABLE: &str = "BENCH_SKILLS_REPO";

/// Where the skills and the agent prompt come from: `BENCH_SKILLS_REPO`, else the folder chosen in the settings, else
/// the owner's repo.
pub fn skills_repo() -> Result<PathBuf> {
    if let Some(repo) = std::env::var_os(VARIABLE) {
        return Ok(repo.into());
    }
    Ok(chosen_repo(&repo_file())?.unwrap_or_else(|| SKILLS_REPO.into()))
}

/// For the windows and `bbench` alike, from the next version or benchmark on.
pub fn set_skills_repo(repo: &Path) -> Result<()> {
    if std::env::var_os(VARIABLE).is_some() {
        return Err(format!("{VARIABLE} is set, and it wins over this choice"));
    }
    choose_repo(&repo_file(), repo)
}

fn repo_file() -> PathBuf {
    state_dir().join("skills-repo.txt")
}

/// One that is there and does not read is an error: other skills than the chosen ones must not be measured.
fn chosen_repo(file: &Path) -> Result<Option<PathBuf>> {
    match patiently(|| fs::read_to_string(file)) {
        Ok(text) => Ok(Some(text.into())),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(at(file)(e)),
    }
}

fn choose_repo(file: &Path, repo: &Path) -> Result<()> {
    if !repo.join("skills").is_dir() {
        return Err(format!(
            "{} has no \"skills\" folder. Choose the folder that holds it.",
            repo.display()
        ));
    }
    let text = repo
        .to_str()
        .ok_or_else(|| format!("{} is no plain path", repo.display()))?;
    if let Some(folder) = file.parent() {
        fs::create_dir_all(folder).map_err(at(folder))?;
    }
    write_text(file, text)
}

const FRAMES: u64 = 24;

pub fn is_video(path: &Path) -> bool {
    path.extension().is_some_and(|e| {
        ["mp4", "webm", "mov"]
            .iter()
            .any(|v| e.eq_ignore_ascii_case(v))
    })
}

pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

pub fn skill_commits(repo: &Path, limit: usize) -> Result<Vec<SkillCommit>> {
    let limit = format!("--max-count={limit}");
    let log = git(
        repo,
        &["log", &limit, "--date=short", "--format=%h%x09%ad%x09%s"],
    )?;
    Ok(log
        .lines()
        .filter_map(|line| {
            let mut parts = line.splitn(3, '\t');
            Some(SkillCommit {
                hash: parts.next()?.into(),
                date: parts.next()?.into(),
                subject: parts.next()?.into(),
            })
        })
        .collect())
}

fn git(repo: &Path, args: &[&str]) -> Result<String> {
    process::output(Command::new("git").arg("-C").arg(repo).args(args))
}

/// Whether an experiment can be made as asked; gives its case, with the minutes it will have, and versions.
pub fn check(store: &Store, new: &NewExperiment) -> Result<(Case, Vec<Version>)> {
    checked(store, new).map(|(case, versions, _)| (case, versions))
}

/// `check`, and the skills repo that it was checked against; none when no version has skills, and then it is not read.
fn checked(store: &Store, new: &NewExperiment) -> Result<(Case, Vec<Version>, Option<PathBuf>)> {
    if !(1..=5).contains(&new.repeats) {
        return Err("each version is built 1 to 5 times".into());
    }
    if new.parallel == 0 {
        return Err("at least one build runs at a time".into());
    }
    if new.versions.is_empty() {
        return Err("choose at least one version".into());
    }
    if let Some(reviewer) = &new.review {
        reviews::check(reviewer)?;
    }
    let mut case = store::case(store, &new.case)?;
    if let Some(minutes) = new.minutes {
        if !(1..=MOST_MINUTES).contains(&minutes) {
            return Err(format!("a build gets 1 to {MOST_MINUTES} minutes"));
        }
        case.minutes = minutes;
    }
    check_case(&case, &store.case_dir(&case.id))?;
    let mut versions: Vec<Version> = Vec::new();
    let mut repo = None;
    for id in &new.versions {
        // Windows takes `a` and `A` for one folder.
        if versions.iter().any(|v| v.id.eq_ignore_ascii_case(id)) {
            return Err(format!("version \"{id}\" is chosen twice"));
        }
        let version = store::version(store, id)?;
        store::check_version(&version)?;
        if !matches!(version.skills, Skills::None) && repo.is_none() {
            repo = Some(skills_repo()?);
        }
        if let (Skills::Commit(commit), Some(repo)) = (&version.skills, &repo) {
            commit_files(repo, commit)?;
        }
        versions.push(version);
    }
    Ok((case, versions, repo))
}

/// What `check` asks of a new experiment, asked again of one on disk before any work on it: its files can be old or
/// damaged, and the work makes file names of what they hold.
pub fn check_frozen(experiment: &Experiment) -> Result<()> {
    check_case(&experiment.case, &experiment.case_dir)?;
    for version in &experiment.versions {
        store::check_version(version).map_err(|e| format!("version \"{}\": {e}", version.id))?;
    }
    for review in &experiment.reviews {
        if review.state != ReviewState::Done {
            reviews::check(&review.reviewer).map_err(|e| format!("{}: {e}", review.id))?;
        }
    }
    for (i, run) in experiment.runs.iter().enumerate() {
        if let Some(other) = experiment.runs[..i]
            .iter()
            .find(|r| r.id.eq_ignore_ascii_case(&run.id))
        {
            return Err(format!(
                "the runs \"{}\" and \"{}\" are one folder on Windows",
                other.id, run.id
            ));
        }
    }
    Ok(())
}

pub fn create(store: &Store, new: &NewExperiment) -> Result<String> {
    let (case, versions, repo) = checked(store, new)?;
    let created = now();
    let all = store.root().join("experiments");
    fs::create_dir_all(&all).map_err(at(&all))?;
    let (id, folder) = new_folder(store, &format!("{created}-{}", case.id))?;
    let repo = repo.as_deref();
    let frozen = fill(store, new, &case, &versions, created, repo, &folder);
    if frozen.is_err() {
        let _ = fs::remove_dir_all(&folder);
    }
    frozen.map(|()| id)
}

fn new_folder(store: &Store, stem: &str) -> Result<(String, PathBuf)> {
    for n in 1.. {
        let id = if n == 1 {
            stem.into()
        } else {
            format!("{stem}-{n}")
        };
        check_id(&id)?;
        let folder = store.experiment_dir(&id);
        match fs::create_dir(&folder) {
            Ok(()) => return Ok((id, folder)),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(at(&folder)(e)),
        }
    }
    unreachable!()
}

pub fn check_case(case: &Case, folder: &Path) -> Result<()> {
    let wrong = |what: String| Err(format!("case \"{}\": {what}", case.id));
    if case.minutes == 0 {
        return wrong("the time limit is 0 minutes".into());
    }
    if !folder.join("prompt.md").is_file() {
        return wrong("prompt.md is missing".into());
    }
    for (i, view) in case.views.iter().enumerate() {
        check_id(&view.name)?;
        if case.views[..i]
            .iter()
            .any(|v| v.name.eq_ignore_ascii_case(&view.name))
        {
            return wrong(format!("two views are called {}", view.name));
        }
        if let Some(reference) = &view.reference {
            let inside = reference
                .components()
                .all(|c| matches!(c, std::path::Component::Normal(_)));
            // Only `refs/` is given to a build.
            let file = folder.join(reference);
            if !inside || !reference.starts_with("refs") || !file.is_file() {
                return wrong(format!("{} is not a file in refs/", reference.display()));
            }
            if !lies_in(folder, &file)? {
                return wrong(format!(
                    "{} leads out of the case folder",
                    reference.display()
                ));
            }
        }
    }
    check_links(&folder.join("refs")).or_else(wrong)
}

/// Whether the file is in the folder where it really is: a junction or symlink on the way could lead to any file of
/// the PC.
pub fn lies_in(folder: &Path, file: &Path) -> Result<bool> {
    let real = |path: &Path| fs::canonicalize(path).map_err(at(path));
    Ok(real(file)?.starts_with(real(folder)?))
}

/// Refuses a junction, symlink or another reparse point anywhere in `folder`, itself included: what is behind one is
/// not of the case, and all in `refs/` goes to a reviewer.
pub fn check_links(folder: &Path) -> Result<()> {
    if is_link(folder) {
        return Err(format!("{} is a link to somewhere else", folder.display()));
    }
    if folder.is_dir() {
        for path in entries(folder)? {
            check_links(&path)?;
        }
    }
    Ok(())
}

/// The first of every version, then the second of every version. `mixed` draws the order of the versions anew in each
/// round, so that the first builds a blind ranker sees are not those of the first versions.
fn run_order(versions: &[String], repeats: u32, mixed: bool) -> Vec<String> {
    (1..=repeats)
        .flat_map(|n| {
            let round = versions.iter().map(|v| format!("{v}-{n}")).collect();
            if mixed { shuffled(round) } else { round }
        })
        .collect()
}

fn fill(
    store: &Store,
    new: &NewExperiment,
    case: &Case,
    versions: &[Version],
    created: u64,
    repo: Option<&Path>,
    folder: &Path,
) -> Result<()> {
    let case_dir = folder.join("case");
    copy_dir(&store.case_dir(&case.id), &case_dir)?;
    if new.minutes.is_some() {
        write_json(&case_dir.join("case.json"), case)?;
    }
    for file in entries(&case_dir.join("refs"))? {
        if is_video(&file) {
            extract_frames(&file)?;
        }
    }
    prompt::freeze(folder)?;
    for version in versions {
        let target = folder.join("versions").join(&version.id);
        fs::create_dir_all(&target).map_err(at(&target))?;
        match (&version.skills, repo) {
            (Skills::WorkingCopy, Some(repo)) => copy_working(repo, &target)?,
            (Skills::Commit(commit), Some(repo)) => archive_commit(repo, commit, &target)?,
            // Without skills; a repo was found for every other.
            _ => {}
        }
        write_json(&target.join("version.json"), version)?;
    }
    let runs = run_order(&new.versions, new.repeats, new.human_first);
    for run in &runs {
        let dir = folder.join("runs").join(run);
        fs::create_dir_all(&dir).map_err(at(&dir))?;
        write_json(&dir.join("outcome.json"), &Outcome::default())?;
    }
    if let Some(reviewer) = &new.review {
        reviews::add(folder, reviewer, &new.by)?;
    }
    let title = if new.title.trim().is_empty() {
        &case.title
    } else {
        &new.title
    };
    write_json(
        &folder.join("experiment.json"),
        &ExperimentFile {
            title: title.clone(),
            created,
            by: new.by.clone(),
            parallel: new.parallel,
            human_first: new.human_first,
            mixed: new.human_first,
            case: case.id.clone(),
            versions: new.versions.clone(),
            runs,
        },
    )
}

/// The folder of the frames of a video reference.
pub fn frames_dir(video: &Path) -> PathBuf {
    let mut name = video.file_name().unwrap_or_default().to_os_string();
    name.push("-frames");
    video.with_file_name(name)
}

/// 24 frames, evenly spaced from the first to the last, so that every version gets the same ones. A video with
/// fewer gives all it has.
fn extract_frames(video: &Path) -> Result<()> {
    // Counted, not computed from the duration: that can be missing, or longer than the pictures.
    let text = process::output(
        Command::new("ffprobe")
            .args(["-v", "error", "-select_streams", "v:0", "-count_frames"])
            .args(["-show_entries", "stream=nb_read_frames", "-of", "csv=p=0"])
            .arg(video),
    )?;
    let count: u64 = text
        .trim()
        .trim_end_matches(',')
        .parse()
        .ok()
        .filter(|&n| n > 0)
        .ok_or_else(|| format!("{}: ffprobe finds no pictures", video.display()))?;
    let mut picked: Vec<u64> = (0..FRAMES)
        .map(|i| (i * (count - 1) + (FRAMES - 1) / 2) / (FRAMES - 1))
        .collect();
    picked.dedup();
    let select: Vec<String> = picked.iter().map(|n| format!(r"eq(n\,{n})")).collect();
    let folder = frames_dir(video);
    fs::create_dir_all(&folder).map_err(at(&folder))?;
    process::output(
        Command::new("ffmpeg")
            .args(["-v", "error", "-i"])
            .arg(video)
            .args([
                "-vf",
                &format!("select={}", select.join("+")),
                "-fps_mode",
                "passthrough",
            ])
            .arg(folder.join("%02d.png")),
    )?;
    Ok(())
}

/// The skills and the agent prompt as they are on disk, with edits that are not committed.
fn copy_working(repo: &Path, target: &Path) -> Result<()> {
    copy_dir(&repo.join("skills"), &target.join("skills"))?;
    let agent = repo.join("agents").join("blender.md");
    if agent.is_file() {
        fs::copy(&agent, target.join("agent.md")).map_err(at(&agent))?;
    }
    Ok(())
}

/// What of the skills and the agent prompt a commit holds.
pub fn commit_files(repo: &Path, commit: &str) -> Result<String> {
    if commit.len() < 4 || !commit.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err(format!("\"{commit}\" is not a commit hash"));
    }
    let listed = git(
        repo,
        &[
            "ls-tree",
            "--name-only",
            commit,
            "skills",
            "agents/blender.md",
        ],
    )?;
    if !listed.lines().any(|l| l == "skills") {
        return Err(format!("commit {commit} has no skills folder"));
    }
    Ok(listed)
}

/// The same from a commit, with `git archive`: it only reads the repo.
fn archive_commit(repo: &Path, commit: &str, target: &Path) -> Result<()> {
    let listed = commit_files(repo, commit)?;
    let tar = target.join("skills.tar");
    let mut archive = Command::new("git");
    archive
        .arg("-C")
        .arg(repo)
        .args(["archive", "--format=tar", "-o"]);
    archive.arg(&tar).arg(commit).args(listed.lines());
    process::output(&mut archive)?;
    // Windows' own tar: the one of Git reads `C:` as a remote host.
    let system =
        std::env::var_os("SystemRoot").map_or_else(|| PathBuf::from(r"C:\Windows"), PathBuf::from);
    process::output(
        Command::new(system.join("System32").join("tar.exe"))
            .arg("-xf")
            .arg(&tar)
            .arg("-C")
            .arg(target),
    )?;
    fs::remove_file(&tar).map_err(at(&tar))?;
    let agents = target.join("agents");
    if agents.is_dir() {
        fs::rename(agents.join("blender.md"), target.join("agent.md")).map_err(at(&agents))?;
        fs::remove_dir_all(&agents).map_err(at(&agents))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_version_gets_its_first_build_before_any_second() {
        let versions = ["a".to_string(), "b-1".to_string()];
        assert_eq!(
            run_order(&versions, 3, false),
            ["a-1", "b-1-1", "a-2", "b-1-2", "a-3", "b-1-3"]
        );
    }

    #[test]
    fn a_mixed_order_still_builds_every_version_once_in_each_round() {
        let versions: Vec<String> = (0..8).map(|v| format!("v{v}")).collect();
        let order = run_order(&versions, 3, true);
        // The same in all three rounds by chance: once in 10^13.
        assert_ne!(order, run_order(&versions, 3, false));
        assert_eq!(order.len(), 24);
        for (n, round) in (1..).zip(order.chunks(8)) {
            let mut round = round.to_vec();
            round.sort();
            let all: Vec<String> = versions.iter().map(|v| format!("{v}-{n}")).collect();
            assert_eq!(round, all);
        }
    }

    #[test]
    fn a_reference_through_a_junction_out_of_the_case_is_refused() {
        let root = std::env::temp_dir().join(format!("bench-junction-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let folder = root.join("case");
        fs::create_dir_all(folder.join("refs")).unwrap();
        fs::create_dir_all(root.join("elsewhere")).unwrap();
        fs::write(folder.join("prompt.md"), "A box.").unwrap();
        fs::write(root.join("elsewhere/secret.png"), "").unwrap();
        let made = Command::new("cmd")
            .args(["/c", "mklink", "/J"])
            .args([folder.join("refs").join("out"), root.join("elsewhere")])
            .output()
            .unwrap();
        assert!(made.status.success(), "{made:?}");
        let case = |reference: &str| Case {
            id: "box".into(),
            title: "Box".into(),
            minutes: 1,
            views: vec![crate::View {
                name: "front".into(),
                yaw: 0.0,
                pitch: 0.0,
                reference: Some(reference.into()),
            }],
        };
        let error = check_case(&case("refs/out/secret.png"), &folder).unwrap_err();
        assert!(error.contains("leads out"), "{error}");
        // Also where no view names a file behind it: all in refs/ goes to a reviewer.
        fs::write(folder.join("refs/own.png"), "").unwrap();
        let error = check_case(&case("refs/own.png"), &folder).unwrap_err();
        assert!(error.contains("is a link"), "{error}");
        fs::remove_dir(folder.join("refs").join("out")).unwrap();
        assert_eq!(check_case(&case("refs/own.png"), &folder), Ok(()));
        // refs/ itself one.
        fs::rename(folder.join("refs"), root.join("real")).unwrap();
        let made = Command::new("cmd")
            .args(["/c", "mklink", "/J"])
            .args([folder.join("refs"), root.join("real")])
            .output()
            .unwrap();
        assert!(made.status.success(), "{made:?}");
        assert!(check_case(&case("refs/own.png"), &folder).is_err());
        fs::remove_dir(folder.join("refs")).unwrap();
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_chosen_skills_folder_is_kept_only_when_it_holds_skills() {
        let root = std::env::temp_dir().join(format!("bench-repo-{}", std::process::id()));
        let (file, repo) = (root.join("state/skills-repo.txt"), root.join("mine é"));
        fs::create_dir_all(repo.join("skills")).unwrap();
        assert_eq!(chosen_repo(&file), Ok(None));
        choose_repo(&file, &repo).unwrap();
        assert!(choose_repo(&file, &repo.join("skills")).is_err());
        assert_eq!(chosen_repo(&file), Ok(Some(repo)));
        fs::write(&file, [0xff]).unwrap();
        assert!(chosen_repo(&file).is_err());
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn create_freezes_the_case_and_reads_back() {
        let root = std::env::temp_dir().join(format!("bench-create-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("cases/box/refs")).unwrap();
        fs::write(
            root.join("cases/box/case.json"),
            r#"{"title":"Box","minutes":1,"views":[]}"#,
        )
        .unwrap();
        fs::write(root.join("cases/box/prompt.md"), "A box.").unwrap();
        let store = Store::open(&root).unwrap();
        let version = Version {
            id: "bare".into(),
            title: "Bare".into(),
            model: "claude-haiku-5-5".into(),
            effort: "low".into(),
            skills: Skills::None,
        };
        store.save_version(&version).unwrap();
        let mut new = NewExperiment {
            title: String::new(),
            case: "box".into(),
            versions: vec!["bare".into()],
            repeats: 6,
            parallel: 1,
            minutes: None,
            by: String::new(),
            review: None,
            human_first: false,
        };
        assert!(store.create(&new).is_err());
        new.repeats = 2;
        let id = store.create(&new).unwrap();
        // Later edits do not reach it.
        fs::write(root.join("cases/box/prompt.md"), "A ball.").unwrap();
        let experiment = store.experiment(&id).unwrap();
        assert_eq!(
            fs::read_to_string(experiment.case_dir.join("prompt.md")).unwrap(),
            "A box."
        );
        // Every build is told how to run Blender; a benchmark from before there was such a text goes on without.
        let text = || prompt::build(&experiment, Path::new("blender.exe")).unwrap();
        assert!(text().contains("always on the GPU"));
        fs::remove_file(
            root.join("experiments")
                .join(&id)
                .join("running-blender.md"),
        )
        .unwrap();
        assert!(!text().contains("always on the GPU"));
        assert_eq!(experiment.title, "Box");
        assert_eq!(experiment.versions, [version]);
        let runs: Vec<_> = experiment
            .runs
            .iter()
            .map(|r| (r.version.as_str(), r.number))
            .collect();
        assert_eq!(runs, [("bare", 1), ("bare", 2)]);
        assert_eq!(store.experiments().unwrap().len(), 1);

        // Other minutes are of that benchmark alone.
        assert_eq!(experiment.case.minutes, 1);
        new.minutes = Some(7);
        let id = store.create(&new).unwrap();
        assert_eq!(store.experiment(&id).unwrap().case.minutes, 7);
        assert_eq!(store.cases().unwrap()[0].minutes, 1);
        for wrong in [0, MOST_MINUTES + 1] {
            new.minutes = Some(wrong);
            assert!(store.create(&new).is_err());
        }

        // A benchmark outlives the version it was made with.
        assert!(store.remove_version("../cases/box/case").is_err());
        for _ in 0..2 {
            store.remove_version("bare").unwrap();
        }
        assert_eq!(store.versions(), Ok(vec![]));
        assert_eq!(store.cases().unwrap().len(), 1);
        assert_eq!(store.experiment(&id).unwrap().versions[0].id, "bare");
        fs::remove_dir_all(&root).unwrap();
    }
}
