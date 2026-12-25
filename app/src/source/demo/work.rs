//! Invented work of the agents: the same run did the same after the same time, so it goes on as the clock does.

use bench::{Activity, Case, Experiment, ReviewState, Reviewer, State, Step, Version};

use super::{building, done, ended, experiment, left_out, reviews, waiting};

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

    // One is new, and one says nothing for a while.
    let mut four = experiment(
        "four",
        "Does more effort help?",
        now - 5200,
        case,
        &all[..4],
        vec![
            vec![done(872.0, 1.94, 3264), building(now - 1130), waiting("")],
            vec![failed(), building(now - 21), waiting("")],
            vec![building(now - 262), waiting(""), waiting("")],
            vec![building(now - 704), waiting(""), waiting("")],
        ],
    );
    four.parallel = 4;

    let begun = |i: u64| building(now - 90 - 173 * i);
    let mut many = experiment(
        "many",
        "Six versions of the wooden crate",
        now - 5000,
        case,
        &all,
        vec![
            vec![done(872.0, 1.94, 3264), begun(0), waiting("")],
            vec![failed(), begun(1), waiting("")],
            vec![done(604.0, 0.71, 2048), begun(2), waiting("")],
            vec![left_out(), begun(3), waiting("")],
            vec![begun(4), begun(5), waiting("")],
            vec![begun(6), begun(7), waiting("")],
        ],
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
    let one = experiment(
        "one",
        "Four hours for one crate",
        now - 11_400,
        &hours,
        &all[..2],
        vec![vec![building(now - 11_300)], vec![done(9300.0, 8.2, 5120)]],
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

    let mut stages = vec![one, usual, four, many, first_seconds, pictures, reviewed];
    for experiment in &mut stages {
        experiment.human_first = true;
    }
    stages
}
