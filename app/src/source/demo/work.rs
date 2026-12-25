//! Invented work of the agents: the same run did the same after the same time, so it goes on as the clock does.

use bench::{
    Activity, Case, Experiment, Outcome, ReviewState, Reviewer, Skills, State, Step, Version,
};

use super::{building, done, ended, experiment, reviews, version, waiting};

/// What this run did in the `worked` seconds since it began.
pub fn of(run: &str, started: u64, worked: u64) -> Activity {
    let mut seed = run
        .bytes()
        .fold(7u64, |a, b| a.wrapping_mul(31).wrapping_add(b.into()));
    let mut dice = |of: u64| {
        seed = seed
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (seed >> 33) % of
    };
    let mut steps = Vec::new();
    let mut at = 6 + dice(4);
    if worked < at {
        return Activity {
            now: Step::Starting,
            steps,
            heard: None,
        };
    }
    loop {
        // It thinks, then does something.
        let step = match (steps.len(), steps.last()) {
            // The brief, the reference and the skills.
            (0 | 1 | 3, _) => Step::Reading,
            (2, _) => Step::Looking,
            (_, Some(Step::Writing)) if dice(5) > 0 => Step::Blender,
            (_, Some(Step::Blender)) if dice(5) > 1 => Step::Looking,
            (_, Some(Step::Looking | Step::Reading)) if dice(4) == 0 => Step::Reading,
            (_, Some(Step::Looking)) if dice(4) == 0 => Step::Looking,
            _ if dice(8) == 0 => Step::Command,
            _ => Step::Writing,
        };
        let takes = match step {
            // Now and then a render that takes its time.
            Step::Blender if dice(12) == 0 => 280,
            Step::Blender => 6 + dice(24),
            Step::Writing => 4 + dice(14),
            _ => 1 + dice(3),
        };
        for (now, takes) in [(Step::Thinking, 2 + dice(12)), (step, takes)] {
            if worked < at + takes {
                return Activity {
                    now,
                    steps,
                    heard: Some(started + at),
                };
            }
            at += takes;
        }
        steps.push(step);
    }
}

/// Blind ones at work in every stage, for the pictures of the page that shows them.
pub fn stages(now: u64, case: &Case, versions: &[Version]) -> Vec<Experiment> {
    let all: Vec<&Version> = versions.iter().collect();
    let built = || ended(State::Built, "", 700.0, 1.2);
    let failed = || ended(State::Failed, "It ran out of time.", 1800.0, 2.0);
    let left_out = || Outcome {
        state: State::LeftOut,
        ..Outcome::default()
    };

    let usual = experiment(
        "usual",
        "Do GPT models need the skills?",
        now - 5200,
        case,
        &all,
        vec![
            vec![done(872.0, 1.94, 3264), built(), waiting("")],
            vec![done(604.0, 0.71, 2048), built(), waiting("")],
            vec![done(1310.0, 2.88, 9840), building(now - 1130), waiting("")],
            vec![failed(), building(now - 262), waiting("")],
            vec![done(806.0, 1.71, 3602), waiting(""), waiting("")],
            vec![done(518.0, 0.0, 2190), waiting(""), waiting("")],
        ],
    );

    let long = |i: usize, title: &str| {
        let model = &versions[i % versions.len()].model;
        version(&format!("long-{i}"), title, model, "high", Skills::None)
    };
    let titles = [
        "Opus 5.6 at very high effort with the skills and the agent of last week",
        "Opus 5.6 at high effort with the skills as they are on this PC now",
        "Sonnet 5.6 at very high effort with the shorter rules for UV unwrapping",
        "Sonnet 5.6 at medium effort, no skills at all",
        "Haiku 5.5 at the highest effort with every skill, also those for animation",
        "GPT-6.3 Astra at very high effort with the skills and the agent of last week",
        "GPT-6.3 Astra at high effort without the skills, only the plain brief",
        "GPT-6.1 Terra at very high effort with the skills as they were in November",
    ];
    let long: Vec<_> = (titles.iter().enumerate())
        .map(|(i, title)| long(i, title))
        .collect();
    let first = [
        done(872.0, 1.94, 3264),
        failed(),
        done(604.0, 0.71, 2048),
        left_out(),
    ];
    let outcomes = (0..long.len()).map(|i| {
        let begun = now - 90 - 173 * i as u64;
        let rest = [waiting(""), waiting(""), waiting("")];
        let begin = [first[i % first.len()].clone(), building(begun)];
        begin.into_iter().chain(rest).collect()
    });
    let mut many = experiment(
        "many",
        "Eight versions of the wooden crate with very long names",
        now - 5000,
        case,
        &long.iter().collect::<Vec<_>>(),
        outcomes.collect(),
    );
    many.parallel = 8;

    let first_seconds = experiment(
        "first",
        "Is the small model enough?",
        now - 5,
        case,
        &all[..3],
        vec![
            vec![building(now - 3), waiting("")],
            vec![building(now - 2), waiting("")],
            vec![waiting(""), waiting("")],
        ],
    );
    let mut hours = case.clone();
    hours.minutes = 240;
    let hundreds = experiment(
        "hundreds",
        "Four hours for one crate",
        now - 11_400,
        &hours,
        &all[..2],
        vec![vec![building(now - 11_300)], vec![building(now - 7000)]],
    );
    let pictures = experiment(
        "pictures",
        "A blind look at three crates",
        now - 5200,
        case,
        &all[..3],
        vec![
            vec![done(872.0, 1.94, 3264), built()],
            vec![done(604.0, 0.71, 2048), built()],
            vec![failed(), ended(State::Photographing, "", 640.0, 0.9)],
        ],
    );
    let mut reviewed = experiment(
        "review",
        "A blind look at three crates",
        now - 5200,
        case,
        &all[..3],
        vec![
            vec![done(872.0, 1.94, 3264), done(904.0, 1.98, 3310)],
            vec![done(604.0, 0.71, 2048), done(655.0, 0.78, 2416)],
            vec![failed(), done(640.0, 0.9, 1980)],
        ],
    );
    let mut review = reviews::asked(&reviewed, Reviewer::default());
    review.state = ReviewState::Reviewing;
    review.started = Some(now - 130);
    reviewed.reviews.push(review);

    let mut stages = vec![usual, many, first_seconds, hundreds, pictures, reviewed];
    for experiment in &mut stages {
        experiment.human_first = true;
    }
    stages
}
