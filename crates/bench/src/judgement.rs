//! The owner's blind ranking and notes: `experiments/<id>/judgement.json`.

use std::collections::HashSet;
use std::fs::File;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::Value;

use crate::figures::Counts;
use crate::files::{at, read_json, write_json};
use crate::freeze::now;
use crate::letters::shuffled;
use crate::store::check_id;
use crate::{Experiment, GRADES, Grade, Judgement, Result, State, Store, worker};

const FILE: &str = "judgement.json";
/// In a file with grades, what stands at `labels`, and the letters are at `LETTERS`. The programs before 0.2.0 drop
/// what they do not know when they write, but they look for a list there: such a file they cannot read, and so never
/// write. They show this text in their error.
const NEWER: &str = "it has grades, so open it with Blender Bench 0.2.0 or later";
const LETTERS: &str = "letters";
const STALE: &str = "The notes of this benchmark were saved elsewhere, such as in another window, since you read \
                     them. Nothing was saved: read them again and repeat your change.";

impl Experiment {
    /// Whether nobody is to be told who made which result: it is for the owner's blind ranking, and the owner has
    /// neither ranked nor skipped. From the start, as the first pictures come while others are still built. Once all
    /// ended without a picture there is nothing to rank.
    pub fn hides_names(&self) -> bool {
        let decided = self
            .judgement
            .as_ref()
            .is_some_and(|j| j.ranked.is_some() || j.skipped.is_some());
        self.human_first
            && !decided
            && self
                .runs
                .iter()
                .any(|r| !matches!(r.outcome.state, State::Failed | State::LeftOut))
    }

    /// Whether, while names are hidden, the order of the runs would tell whose a build is: then nothing is told of one
    /// apart from the others, only how many are where.
    pub fn hides_order(&self) -> bool {
        self.hides_names() && !self.mixed
    }
}

impl Judgement {
    /// Whether the owner wrote a note; a ranking alone is none.
    pub fn has_notes(&self) -> bool {
        let written = |a: &str, b: &str| !a.trim().is_empty() || !b.trim().is_empty();
        !self.overall.trim().is_empty()
            || self.runs.iter().any(|n| written(&n.better, &n.worse))
            || self.versions.iter().any(|n| written(&n.better, &n.worse))
    }

    /// The owner's grade of a run, if it has one.
    pub fn grade(&self, run: &str) -> Option<u8> {
        self.grades.iter().find(|g| g.run == run).map(|g| g.grade)
    }

    /// The order that the grades give, as the store writes it into `order`: the highest first, the same grade a tie,
    /// within it by letter. A result without a grade is not named.
    pub fn order_of_grades(&self) -> Vec<Vec<String>> {
        let of = |grade| {
            let runs = self.labels.iter();
            let tie = runs.filter(|run| self.grade(run) == Some(grade));
            tie.cloned().collect::<Vec<_>>()
        };
        GRADES.rev().map(of).filter(|tie| !tie.is_empty()).collect()
    }
}

/// The one of the experiment in this folder, if the owner has one.
pub fn read(experiment: &Path) -> Result<Option<Judgement>> {
    let file = experiment.join(FILE);
    if !file.is_file() {
        return Ok(None);
    }
    let mut value: Value = read_json(&file)?;
    // Without grades, and as the previews of 0.2.0 wrote them, the letters are at `labels`.
    if let Some(letters) = value.as_object_mut().and_then(|all| all.remove(LETTERS)) {
        value["labels"] = letters;
    }
    serde_json::from_value(value)
        .map(Some)
        .map_err(|e| format!("{}: {e}", file.display()))
}

/// The one place that writes the file.
fn store_file(folder: &Path, judgement: &Judgement) -> Result<()> {
    let file = folder.join(FILE);
    let mut value =
        serde_json::to_value(judgement).map_err(|e| format!("{}: {e}", file.display()))?;
    if !judgement.grades.is_empty() {
        value[LETTERS] = value["labels"].take();
        value["labels"] = NEWER.into();
    }
    write_json(&file, &value)
}

/// Writes anew each file with grades that a preview of 0.2.0 left: as it stands, an older program would drop them.
pub fn protect(store: &Store) -> Result<()> {
    for id in store.experiment_ids()? {
        let file = store.experiment_dir(&id).join(FILE);
        let is_bare = read_json::<Value>(&file).is_ok_and(|v| {
            v["labels"].is_array() && v["grades"].as_array().is_some_and(|g| !g.is_empty())
        });
        if !is_bare {
            continue;
        }
        // Nothing else of the benchmark is read, and no reason is passed on: both could name a run or a version while
        // the names are hidden.
        let protected = locked(store, &id)
            .and_then(|(_lock, folder)| read(&folder)?.map_or(Ok(()), |j| store_file(&folder, &j)));
        if protected.is_err() {
            aside!("The grades of \"{id}\" could not be protected from programs before 0.2.0.");
        }
    }
    Ok(())
}

/// The folder of a benchmark while no other process writes its judgement or removes it; that lasts as long as the files.
fn locked(store: &Store, id: &str) -> Result<([File; 2], PathBuf)> {
    check_id(id)?;
    let folder = store.experiment_dir(id);
    if !folder.join("experiment.json").is_file() {
        return Err(format!("there is no benchmark \"{id}\""));
    }
    let hold = worker::hold(store, id)?;
    let path = folder.join("judgement.lock");
    let lock = File::options()
        .write(true)
        .create(true)
        .truncate(false)
        .open(&path)
        .map_err(at(&path))?;
    lock.lock().map_err(at(&path))?;
    Ok(([hold, lock], folder))
}

/// A finished experiment, locked as `locked` does.
fn opened(store: &Store, id: &str) -> Result<([File; 2], PathBuf, Experiment)> {
    let (lock, folder) = locked(store, id)?;
    let experiment = store.experiment(id)?;
    if !Counts::of(&experiment).is_finished() {
        return Err(format!(
            "\"{id}\" is not finished: a ranking needs all its pictures"
        ));
    }
    Ok((lock, folder, experiment))
}

/// The stored one, else a new one with its letters drawn.
fn draft(experiment: &Experiment) -> Judgement {
    experiment.judgement.clone().unwrap_or_else(|| {
        let with_pictures = experiment
            .runs
            .iter()
            .filter(|r| r.outcome.state == State::Done);
        Judgement {
            labels: shuffled(with_pictures.map(|r| r.id.clone()).collect()),
            ..Judgement::default()
        }
    })
}

fn write(folder: &Path, mut judgement: Judgement) -> Result<Judgement> {
    let millis = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64);
    // Greater than before also within one millisecond, or with a clock that went back.
    judgement.changed = millis.max(judgement.changed + 1);
    store_file(folder, &judgement)?;
    Ok(judgement)
}

/// Each name is one of `known`, and none comes twice.
fn check_names<'a>(
    what: &str,
    names: impl IntoIterator<Item = &'a String>,
    known: &HashSet<&String>,
) -> Result<()> {
    let mut seen = HashSet::new();
    for name in names {
        if !known.contains(name) {
            return Err(format!("\"{name}\" is not {what}"));
        }
        if !seen.insert(name) {
            return Err(format!("\"{name}\" is named twice"));
        }
    }
    Ok(())
}

/// What may be written over the stored one: `given`, with what only the store sets as it is stored.
fn checked(experiment: &Experiment, given: &Judgement) -> Result<Judgement> {
    let Some(stored) = &experiment.judgement else {
        return Err("there is no draft to save over: read it with `judge` first".into());
    };
    if stored.changed > given.changed {
        return Err(STALE.into());
    }
    if given.labels != stored.labels {
        return Err("the letters of the results cannot change".into());
    }
    let lettered: HashSet<&String> = stored.labels.iter().collect();
    if given.grades.iter().any(|g| !GRADES.contains(&g.grade)) {
        return Err("a grade is a whole number from 1 to 10".into());
    }
    check_names(
        "a result with pictures",
        given.grades.iter().map(|g| &g.run),
        &lettered,
    )?;
    // In the order of the letters, however they were given: the same grades are then equal.
    let graded = |run: &String| {
        given.grade(run).map(|grade| Grade {
            run: run.clone(),
            grade,
        })
    };
    let mut next = Judgement {
        grades: stored.labels.iter().filter_map(graded).collect(),
        ranked: stored.ranked,
        blind: stored.blind,
        skipped: stored.skipped,
        changed: stored.changed,
        ..given.clone()
    };
    if stored.ranked.is_some() {
        if next.grades != stored.grades {
            return Err("the ranking is submitted: its grades cannot change".into());
        }
        if next.grades.is_empty() && next.order != stored.order {
            return Err("the ranking is submitted: its order cannot change".into());
        }
        next.order.clone_from(&stored.order);
    } else if !next.grades.is_empty() {
        next.order = next.order_of_grades();
    } else if !stored.grades.is_empty() {
        // The last grade was taken back: the order that came from the grades goes with it.
        next.order.clear();
    }
    if next.order.iter().any(Vec::is_empty) {
        return Err("a place of the order has no result".into());
    }
    check_names(
        "a result with pictures",
        next.order.iter().flatten(),
        &lettered,
    )?;
    check_names(
        "a run of this benchmark",
        given.runs.iter().map(|n| &n.run),
        &experiment.runs.iter().map(|r| &r.id).collect(),
    )?;
    check_names(
        "a version of this benchmark",
        given.versions.iter().map(|n| &n.version),
        &experiment.versions.iter().map(|v| &v.id).collect(),
    )?;
    Ok(next)
}

pub fn judge(store: &Store, id: &str) -> Result<Judgement> {
    let (_lock, folder, experiment) = opened(store, id)?;
    match experiment.judgement {
        Some(stored) => Ok(stored),
        None => write(&folder, draft(&experiment)),
    }
}

pub fn save(store: &Store, id: &str, given: &Judgement) -> Result<Judgement> {
    let (_lock, folder, experiment) = opened(store, id)?;
    write(&folder, checked(&experiment, given)?)
}

pub fn submit(store: &Store, id: &str, given: &Judgement) -> Result<Judgement> {
    let (_lock, folder, experiment) = opened(store, id)?;
    if draft(&experiment).ranked.is_some() {
        return Err(format!("\"{id}\" is ranked already"));
    }
    let mut next = checked(&experiment, given)?;
    if !next.grades.is_empty() {
        // Each grade is of another lettered result.
        let missing = next.labels.len() - next.grades.len();
        if missing > 0 {
            let results = if missing == 1 {
                "result has"
            } else {
                "results have"
            };
            return Err(format!(
                "{missing} {results} no grade yet: every result needs one before the ranking is submitted"
            ));
        }
    }
    if next.order.is_empty() {
        return Err("a ranking needs at least a favourite".into());
    }
    next.ranked = Some(now());
    next.blind = experiment.hides_names();
    write(&folder, next)
}

/// `save` and the skip in one write: no save of another window falls between them.
pub fn skip(store: &Store, id: &str, given: &Judgement) -> Result<Judgement> {
    let (_lock, folder, experiment) = opened(store, id)?;
    let mut next = checked(&experiment, given)?;
    if next.ranked.is_some() {
        return Err(format!("\"{id}\" is ranked already"));
    }
    next.skipped = next.skipped.or_else(|| Some(now()));
    write(&folder, next)
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;
    use crate::RunNote;

    /// A store with the benchmark `e`: versions `a` and `b`, one run each in the given state, deleted when dropped.
    struct Scratch(PathBuf, Store);

    impl Scratch {
        fn new(name: &str, human_first: bool, states: [&str; 2]) -> Self {
            let root =
                std::env::temp_dir().join(format!("bench-judge-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&root);
            let folder = root.join("experiments/e");
            let put = |file: &str, text: String| {
                let file = folder.join(file);
                fs::create_dir_all(file.parent().unwrap()).unwrap();
                fs::write(file, text).unwrap();
            };
            put(
                "experiment.json",
                format!(
                    r#"{{"title":"","created":1,"parallel":1,"human_first":{human_first},"case":"c",
                    "versions":["a","b"],"runs":["a-1","b-1"]}}"#
                ),
            );
            put(
                "case/case.json",
                r#"{"title":"","minutes":1,"views":[]}"#.into(),
            );
            for (version, state) in ["a", "b"].into_iter().zip(states) {
                put(
                    &format!("versions/{version}/version.json"),
                    r#"{"title":"","model":"m","effort":"low","skills":"none"}"#.into(),
                );
                put(
                    &format!("runs/{version}-1/outcome.json"),
                    format!(r#"{{"state":"{state}"}}"#),
                );
            }
            let store = Store::open(&root).unwrap();
            Self(root, store)
        }

        fn hides(&self) -> bool {
            self.1.experiment("e").unwrap().hides_names()
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn favourite(judgement: &Judgement, run: &str) -> Judgement {
        Judgement {
            order: vec![vec![run.into()]],
            ..judgement.clone()
        }
    }

    #[test]
    fn the_letters_are_drawn_once_and_kept() {
        let scratch = Scratch::new("letters", false, ["done", "done"]);
        let first = scratch.1.judge("e").unwrap();
        let mut sorted = first.labels.clone();
        sorted.sort();
        assert_eq!(sorted, ["a-1", "b-1"]);
        for _ in 0..20 {
            assert_eq!(scratch.1.judge("e").unwrap(), first);
        }
        let mut other = first.clone();
        other.labels.reverse();
        assert!(scratch.1.save_judgement("e", &other).is_err());
        assert_eq!(scratch.1.judge("e").unwrap(), first);
        // A failed run has no letter, and a benchmark at work has none at all.
        let failed = Scratch::new("letters-failed", false, ["failed", "done"]);
        assert_eq!(failed.1.judge("e").unwrap().labels, ["b-1"]);
        let at_work = Scratch::new("letters-work", false, ["built", "done"]);
        assert!(at_work.1.judge("e").is_err());
        assert!(at_work.1.skip_ranking("e", &first).is_err());
    }

    #[test]
    fn after_the_ranking_the_order_is_fixed_and_the_notes_are_not() {
        let scratch = Scratch::new("fixed", true, ["done", "done"]);
        let draft = scratch.1.judge("e").unwrap();
        assert!(scratch.1.submit_ranking("e", &draft).is_err());
        for wrong in [
            favourite(&draft, "c-1"),
            Judgement {
                order: vec![vec!["a-1".into()], vec!["a-1".into()]],
                ..draft.clone()
            },
            Judgement {
                order: vec![vec![]],
                ..draft.clone()
            },
            Judgement {
                runs: vec![RunNote {
                    run: "c-1".into(),
                    ..RunNote::default()
                }],
                ..draft.clone()
            },
        ] {
            assert!(scratch.1.save_judgement("e", &wrong).is_err(), "{wrong:?}");
        }
        let ranked = scratch
            .1
            .submit_ranking("e", &favourite(&draft, "a-1"))
            .unwrap();
        assert!(ranked.ranked.is_some() && ranked.blind);
        assert!(
            scratch
                .1
                .save_judgement("e", &favourite(&ranked, "b-1"))
                .is_err()
        );
        assert!(scratch.1.submit_ranking("e", &ranked).is_err());
        assert!(scratch.1.skip_ranking("e", &ranked).is_err());
        // What only the store sets stays, whatever the caller gives.
        let noted = Judgement {
            overall: "the lid".into(),
            ranked: None,
            blind: false,
            ..ranked.clone()
        };
        let saved = scratch.1.save_judgement("e", &noted).unwrap();
        assert_eq!(
            (saved.ranked, saved.blind, &*saved.overall, &saved.order),
            (ranked.ranked, true, "the lid", &ranked.order)
        );
    }

    fn graded(judgement: &Judgement, grades: &[(&str, u8)]) -> Judgement {
        let grades = grades.iter().map(|&(run, grade)| Grade {
            run: run.into(),
            grade,
        });
        Judgement {
            grades: grades.collect(),
            ..judgement.clone()
        }
    }

    #[test]
    fn a_file_from_before_grades_reads_and_ranks_as_before() {
        let scratch = Scratch::new("old", false, ["done", "done"]);
        let file = scratch.0.join("experiments/e").join(FILE);
        fs::write(&file, r#"{"labels":["b-1","a-1"],"order":[["b-1"]]}"#).unwrap();
        let old = scratch.1.judge("e").unwrap();
        assert!(old.grades.is_empty());
        let ranks = crate::figures::human_ranking(&scratch.1.experiment("e").unwrap(), &old);
        let ranks: Vec<_> = ranks
            .iter()
            .map(|r| (&*r.version, r.wins, r.mean_grade))
            .collect();
        assert_eq!(ranks, [("b", 100.0, None), ("a", 0.0, None)]);
        // Its order is the caller's, as a draft and once submitted.
        let draft = scratch
            .1
            .save_judgement("e", &favourite(&old, "a-1"))
            .unwrap();
        assert_eq!(draft.order, [["a-1"]]);
        let ranked = scratch.1.submit_ranking("e", &draft).unwrap();
        assert_eq!(ranked.order, [["a-1"]]);
        assert!(
            scratch
                .1
                .save_judgement("e", &graded(&ranked, &[("a-1", 9), ("b-1", 2)]))
                .is_err()
        );
    }

    #[test]
    fn the_grades_set_the_order_until_it_is_submitted() {
        let scratch = Scratch::new("grades", false, ["done", "done"]);
        let drawn = scratch.1.judge("e").unwrap();
        // A draft with an order from before: the first grade takes over, and the given order is not used.
        let old = scratch
            .1
            .save_judgement("e", &favourite(&drawn, "a-1"))
            .unwrap();
        let save = |judgement: &Judgement| scratch.1.save_judgement("e", judgement).unwrap();
        let one = save(&graded(&old, &[("b-1", 3)]));
        assert_eq!(one.order, [["b-1"]]);
        let two = save(&graded(&one, &[("b-1", 3), ("a-1", 8)]));
        assert_eq!(two.order, [["a-1"], ["b-1"]]);
        let changed = save(&graded(&two, &[("a-1", 2), ("b-1", 3)]));
        assert_eq!(changed.order, [["b-1"], ["a-1"]]);
        let none = save(&graded(&changed, &[]));
        assert!(none.order.is_empty() && none.grades.is_empty());
        let tied = save(&graded(&none, &[("a-1", 7), ("b-1", 7)]));
        assert_eq!(tied.order, std::slice::from_ref(&drawn.labels));
    }

    #[test]
    fn wrong_grades_are_refused_and_submitted_ones_are_fixed() {
        let scratch = Scratch::new("wrong-grades", false, ["done", "done"]);
        let draft = scratch.1.judge("e").unwrap();
        for wrong in [
            &[("a-1", 0)][..],
            &[("a-1", 11)],
            &[("c-1", 5)],
            &[("a-1", 5), ("a-1", 6)],
        ] {
            let wrong = graded(&draft, wrong);
            assert!(scratch.1.save_judgement("e", &wrong).is_err(), "{wrong:?}");
        }
        // A failed run has no letter.
        let failed = Scratch::new("wrong-grades-failed", false, ["failed", "done"]);
        let other = failed.1.judge("e").unwrap();
        assert!(
            failed
                .1
                .save_judgement("e", &graded(&other, &[("a-1", 5)]))
                .is_err()
        );

        let one_missing = graded(&draft, &[("a-1", 10)]);
        let error = scratch.1.submit_ranking("e", &one_missing).unwrap_err();
        assert!(error.starts_with("1 result has no grade"), "{error}");
        let ranked = scratch
            .1
            .submit_ranking("e", &graded(&draft, &[("a-1", 10), ("b-1", 1)]))
            .unwrap();
        for changed in [&[("a-1", 9), ("b-1", 1)][..], &[("a-1", 10)], &[]] {
            let changed = graded(&ranked, changed);
            assert!(
                scratch.1.save_judgement("e", &changed).is_err(),
                "{changed:?}"
            );
        }
        // The same grades in another order are no change, and notes are still written.
        let noted = Judgement {
            overall: "the lid".into(),
            ..graded(&ranked, &[("b-1", 1), ("a-1", 10)])
        };
        let saved = scratch.1.save_judgement("e", &noted).unwrap();
        assert_eq!(
            (&saved.grades, &saved.order, &*saved.overall),
            (&ranked.grades, &ranked.order, "the lid")
        );
    }

    /// The part of the file that 0.1.0 and 0.1.1 cannot do without: what they can read, they write anew with only what
    /// they know.
    #[derive(Debug, serde::Deserialize)]
    struct Old {
        labels: Vec<String>,
    }

    fn old_read(scratch: &Scratch) -> std::result::Result<Old, String> {
        read_json(&scratch.0.join("experiments/e").join(FILE))
    }

    #[test]
    fn an_older_program_cannot_read_what_has_grades() {
        let scratch = Scratch::new("guarded", false, ["done", "done"]);
        let draft = scratch.1.judge("e").unwrap();
        assert_eq!(old_read(&scratch).unwrap().labels, draft.labels);
        let grades = graded(&draft, &[("a-1", 7)]);
        let saved = scratch.1.save_judgement("e", &grades).unwrap();
        let refused = old_read(&scratch).unwrap_err();
        assert!(refused.contains("0.2.0"), "{refused}");
        assert_eq!(scratch.1.judge("e").unwrap(), saved);
    }

    #[test]
    fn grades_as_a_preview_stored_them_are_read_and_protected() {
        let scratch = Scratch::new("preview", false, ["done", "done"]);
        let file = scratch.0.join("experiments/e").join(FILE);
        let preview = r#"{"labels":["b-1","a-1"],"order":[["a-1"]],"grades":[{"run":"a-1","grade":9}],"changed":5}"#;
        fs::write(&file, preview).unwrap();
        let read = scratch.1.judge("e").unwrap();
        assert_eq!((read.grade("a-1"), read.changed), (Some(9), 5));
        // Nothing else of the benchmark is read: what is damaged there does not leave the grades unprotected.
        let outcome = scratch.0.join("experiments/e/runs/a-1/outcome.json");
        let sound = fs::read_to_string(&outcome).unwrap();
        fs::write(&outcome, "{").unwrap();
        scratch.1.protect_grades().unwrap();
        assert!(old_read(&scratch).is_err());
        fs::write(&outcome, sound).unwrap();
        assert_eq!(scratch.1.judge("e").unwrap(), read);
    }

    #[test]
    fn a_save_from_an_older_read_is_refused() {
        let scratch = Scratch::new("stale", false, ["done", "done"]);
        let one = scratch.1.judge("e").unwrap();
        let other = one.clone();
        let text = |judgement: &Judgement, text: &str| Judgement {
            overall: text.into(),
            ..judgement.clone()
        };
        // Also two saves within one millisecond are told apart.
        let saved = scratch.1.save_judgement("e", &text(&one, "one")).unwrap();
        assert!(saved.changed > one.changed);
        let refused = scratch.1.save_judgement("e", &text(&other, "other"));
        assert_eq!(refused, Err(STALE.into()));
        // Nor does a skip write over it.
        let refused = scratch.1.skip_ranking("e", &text(&other, "other"));
        assert_eq!(refused, Err(STALE.into()));
        assert!(
            scratch
                .1
                .submit_ranking("e", &favourite(&other, "a-1"))
                .is_err()
        );
        assert_eq!(scratch.1.judge("e").unwrap().overall, "one");
        assert!(scratch.1.save_judgement("e", &text(&saved, "two")).is_ok());
    }

    #[test]
    fn names_are_hidden_until_ranked_or_skipped() {
        let scratch = Scratch::new("hides", true, ["done", "failed"]);
        assert!(scratch.hides());
        // A draft reveals nothing.
        let draft = scratch.1.judge("e").unwrap();
        assert!(scratch.hides());
        let skipped = scratch.1.skip_ranking("e", &draft).unwrap();
        assert!(skipped.skipped.is_some() && !scratch.hides());
        // Again, it keeps the moment of the first.
        let again = scratch.1.skip_ranking("e", &skipped).unwrap();
        assert_eq!(again.skipped, skipped.skipped);
        // The window that did not see the skip reads again; a ranking after it was not blind.
        let ranking = favourite(&draft, "a-1");
        assert!(scratch.1.submit_ranking("e", &ranking).is_err());
        let ranked = scratch
            .1
            .submit_ranking("e", &favourite(&again, "a-1"))
            .unwrap();
        assert!(ranked.ranked.is_some() && !ranked.blind);

        let ranked_blind = Scratch::new("hides-ranked", true, ["done", "done"]);
        let draft = ranked_blind.1.judge("e").unwrap();
        let ranked = ranked_blind
            .1
            .submit_ranking("e", &favourite(&draft, "b-1"))
            .unwrap();
        assert!(ranked.blind && !ranked_blind.hides());

        for (name, human_first, states) in [
            ("hides-later", false, ["done", "done"]),
            ("hides-nothing", true, ["failed", "failed"]),
        ] {
            assert!(!Scratch::new(name, human_first, states).hides(), "{name}");
        }
        // Not only at the end: the first pictures come earlier.
        assert!(Scratch::new("hides-building", true, ["done", "building"]).hides());
    }
}
