//! Invented rankings and notes of the owner, and what the engine does with new ones, in memory.

use bench::{Experiment, GRADES, Grade, Judgement, Result, RunNote, State, VersionNote};

/// The letters: another order than that of the builds, and the same in every demo.
pub fn drawn(experiment: &Experiment) -> Judgement {
    let done = experiment.runs.iter();
    let done = done.filter(|r| r.outcome.state == State::Done);
    let mut labels: Vec<_> = done.map(|r| r.id.clone()).collect();
    labels.sort_by_key(|id| {
        // The low byte first: two builds of one version differ most there, so they do not stand side by side.
        id.bytes()
            .fold(7u32, |a, b| (a ^ u32::from(b)).wrapping_mul(16_777_619))
            .swap_bytes()
    });
    Judgement {
        labels,
        ..Judgement::default()
    }
}

/// `given` over the stored one, with what only a submit or a skip sets.
pub fn saved(stored: Judgement, given: &Judgement) -> Result<Judgement> {
    if stored.changed > given.changed {
        return Err("The notes were saved elsewhere since you read them.".into());
    }
    if given.grades.iter().any(|g| !GRADES.contains(&g.grade)) {
        return Err("A grade is a whole number from 1 to 10.".into());
    }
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
            return Err("The ranking is submitted: its grades cannot change.".into());
        }
        next.order = stored.order;
    } else if !next.grades.is_empty() || !stored.grades.is_empty() {
        next.order = next.order_of_grades();
    }
    Ok(next)
}

fn of_run(run: &str, better: &str, worse: &str) -> RunNote {
    RunNote {
        run: run.into(),
        better: better.into(),
        worse: worse.into(),
    }
}

fn of_version(version: &str, better: &str, worse: &str) -> VersionNote {
    VersionNote {
        version: version.into(),
        better: better.into(),
        worse: worse.into(),
    }
}

/// What it says fits the pictures of `look`.
pub fn of_crates(experiment: &Experiment, ranked: u64) -> Judgement {
    Judgement {
        order: vec![
            vec!["opus-skills-2".into()],
            vec!["opus-skills-1".into()],
            vec!["sonnet-skills-1".into(), "sonnet-skills-2".into()],
        ],
        runs: vec![
            of_run(
                "opus-skills-2",
                "The brace sits in the frame, as in the picture.",
                "",
            ),
            of_run(
                "opus-skills-1",
                "The right proportions from every side.",
                "The metal corners look a little flat.",
            ),
            of_run(
                "sonnet-skills-1",
                "A good wood colour.",
                "Two braces instead of one, and no metal at all.",
            ),
            of_run(
                "opus-alone-1",
                "",
                "Far too tall. It looks like a cupboard.",
            ),
        ],
        versions: vec![
            of_version(
                "opus-skills",
                "Both builds follow the reference closely.",
                "Little wear on the wood.",
            ),
            of_version("opus-alone", "", "It does not look at the proportions."),
        ],
        overall: "The skills matter more than the size of the model here.".into(),
        ranked: Some(ranked),
        blind: true,
        changed: 1,
        ..drawn(experiment)
    }
}

/// Begun, and not submitted.
pub fn draft_of_stools(experiment: &Experiment) -> Judgement {
    Judgement {
        order: vec![vec!["opus-skills-1".into()]],
        runs: vec![of_run(
            "opus-skills-1",
            "The legs lean outwards evenly.",
            "The edge of the seat is hard.",
        )],
        changed: 1,
        ..drawn(experiment)
    }
}
