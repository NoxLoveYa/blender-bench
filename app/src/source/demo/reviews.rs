//! Invented reviews. What the notes say fits the pictures of `look`.

use bench::{Experiment, PASSES, Review, ReviewState, Reviewer, Score};

/// What the reviewer finds of the three results of a version, and what stands out in all of them.
pub struct Findings {
    pub version: &'static str,
    /// `None`: it failed.
    pub qualities: [Option<f64>; 3],
    /// Shape, joins, materials and details against the quality, in points of 100. Together 0.
    lean: [f64; 4],
    notes: [&'static str; 5],
}

const CRATE_SKILLS: Findings = Findings {
    version: "opus-skills",
    qualities: [Some(86.0), Some(82.0), Some(88.0)],
    lean: [6.0, 1.0, -5.0, -2.0],
    notes: [
        "The brace is let into the frame and both ends meet the corner posts, as in the reference.",
        "The boards have even gaps and stop flush at the frame. The lid is a little thinner than in the reference.",
        "Metal corners sit flat on the posts, with their nails in place. The wood grain runs across two of the side boards.",
        "The proportions match from every side. The bottom boards are plain and have no grain.",
        "A clean frame with square joins. The nails on the back are missing.",
    ],
};

const CRATE_SONNET: Findings = Findings {
    version: "sonnet-skills",
    qualities: [Some(71.0), Some(66.0), Some(69.0)],
    lean: [7.0, -4.0, 1.0, -4.0],
    notes: [
        "Two crossed braces where the reference has one, and they cut into each other in the middle.",
        "The frame and the boards are right. All metal corners are missing.",
        "The braces float a little in front of the boards, which shows from the left.",
        "Good wood colour with visible grain. The lid has no gap to the frame.",
        "The right size and height. The nails and the metal corners were left out.",
    ],
};

const CRATE_ALONE: Findings = Findings {
    version: "opus-alone",
    qualities: [Some(62.0), Some(48.0), Some(57.0)],
    lean: [-9.0, 2.0, 6.0, 1.0],
    notes: [
        "The crate is too tall and its frame is about twice as thick as in the reference.",
        "The diagonal brace is missing on every side.",
        "Three wide boards instead of five, so the sides look like a cupboard. The metal corners are good.",
        "The joins are clean, but the corner posts stand out over the lid.",
        "A convincing wood texture on the wrong shape: the height equals the width.",
    ],
};

const STOOL_SKILLS: Findings = Findings {
    version: "opus-skills",
    qualities: [Some(78.0), Some(74.0), Some(81.0)],
    lean: [3.0, 4.0, -4.0, -3.0],
    notes: [
        "The legs lean outwards evenly and go through the seat, as asked.",
        "The rungs meet the legs without a gap. The edge of the seat is hard, with no bevel.",
        "The grain runs along the legs but stretches over the edge of the seat.",
        "All four feet stand flat. The rungs are at the same height, which a real stool avoids.",
        "A solid seat with the right thickness. The wood is one flat colour underneath.",
    ],
};

const STOOL_SONNET: Findings = Findings {
    version: "sonnet-skills",
    qualities: [Some(72.0), Some(75.0), Some(70.0)],
    lean: [-1.0, -5.0, 5.0, 1.0],
    notes: [
        "The legs end just under the seat instead of in it, which shows from the front.",
        "Good wood with a worn edge on the seat.",
        "One rung goes through its leg and comes out at the other side.",
        "The seat is round and even. The legs are a little thin for a workshop stool.",
        "The rungs and the seat share one wood colour that fits the prompt.",
    ],
};

const STOOL_HAIKU: Findings = Findings {
    version: "haiku-skills",
    qualities: [Some(52.0), Some(47.0), None],
    lean: [4.0, -2.0, -4.0, 2.0],
    notes: [
        "A stool at first sight, but the legs are plain boxes and stand straight.",
        "The seat is a thin plate with sharp edges.",
        "The rungs are missing on two sides.",
        "One colour for all parts, with no grain.",
        "The legs stop short of the floor on the left.",
    ],
};

/// Fable sees a clear order, and Opus likes the bare one of its own model better than that of Sonnet.
pub fn of_crates() -> Vec<(Reviewer, Vec<Findings>)> {
    let own = [
        Findings {
            qualities: [Some(84.0), Some(88.0), Some(85.0)],
            ..CRATE_SKILLS
        },
        Findings {
            qualities: [Some(58.0), Some(61.0), Some(55.0)],
            ..CRATE_SONNET
        },
        Findings {
            qualities: [Some(80.0), Some(77.0), Some(81.0)],
            lean: [-6.0, 3.0, 4.0, -1.0],
            ..CRATE_ALONE
        },
    ];
    vec![
        (by("claude-opus-5-6"), own.into()),
        (
            by("claude-fable-5-2"),
            vec![CRATE_SKILLS, CRATE_SONNET, CRATE_ALONE],
        ),
    ]
}

/// The first two are too close to call.
pub fn of_stools() -> (Reviewer, Vec<Findings>) {
    (
        by("claude-fable-5-2"),
        vec![STOOL_SKILLS, STOOL_SONNET, STOOL_HAIKU],
    )
}

/// For the one that waits for the owner: nobody may see it before.
pub fn of_the_blind_one() -> (Reviewer, Vec<Findings>) {
    let haiku = Findings {
        version: "haiku-skills",
        qualities: [Some(44.0), Some(49.0), None],
        lean: [4.0, -2.0, -4.0, 2.0],
        notes: [
            "Two boards on each side where the reference has five.",
            "It is too low, and the frame has no posts.",
            "One colour for all parts, with no grain.",
            "The metal corners and the brace are missing.",
            "A closed box with clean joins, and little else.",
        ],
    };
    (
        by("claude-fable-5-2"),
        vec![CRATE_SKILLS, CRATE_SONNET, haiku],
    )
}

/// Claude and GPT side by side, by a GPT reviewer.
pub fn of_the_mixed_one() -> (Reviewer, Vec<Findings>) {
    let astra = Findings {
        version: "astra-skills",
        qualities: [Some(83.0), None, None],
        lean: [4.0, 3.0, -4.0, -3.0],
        notes: [
            "The brace meets both corner posts, and the frame is as thick as in the reference.",
            "All boards stop flush at the frame. The lid has no gap to it.",
            "The metal corners are there, but without nails.",
            "The grain runs along every board. The bottom has none.",
            "The right proportions from every side, with square joins.",
        ],
    };
    let terra = Findings {
        version: "terra-skills",
        ..CRATE_SONNET
    };
    (by("gpt-6.2-sol"), vec![CRATE_SKILLS, astra, terra])
}

/// One for the bare Opus, which the owner sees another way.
pub fn of_the_ranked_one() -> (Reviewer, Vec<Findings>) {
    let [(reviewer, own), _] = of_crates().try_into().unwrap_or_else(|_| unreachable!());
    let own = own.into_iter().map(|of| Findings {
        qualities: match of.version {
            "opus-alone" => [Some(84.0), Some(87.0), None],
            "opus-skills" => [Some(74.0), Some(71.0), None],
            _ => of.qualities,
        },
        ..of
    });
    (reviewer, own.collect())
}

fn by(model: &str) -> Reviewer {
    Reviewer {
        model: model.into(),
        effort: "high".into(),
    }
}

/// Asked for and not begun.
pub fn asked(experiment: &Experiment, reviewer: Reviewer) -> Review {
    Review {
        id: format!("review-{}", experiment.reviews.len() + 1),
        reviewer,
        by: String::new(),
        state: ReviewState::Waiting,
        reason: String::new(),
        started: None,
        seconds: 0.0,
        cost_usd: 0.0,
        passes: 0,
        sessions: 0,
        scores: Vec::new(),
    }
}

pub fn finished(
    experiment: &Experiment,
    (reviewer, findings): (Reviewer, Vec<Findings>),
    started: u64,
) -> Review {
    let seed = experiment.reviews.len();
    let score = |of: &Findings, i: usize, quality: f64| Score {
        run: format!("{}-{}", of.version, i + 1),
        shape: mark(quality, of.lean[0]),
        joins: mark(quality, of.lean[1]),
        materials: mark(quality, of.lean[2]),
        details: mark(quality, of.lean[3]),
        quality,
        spread: [3.0, 6.0, 1.0, 4.0][(i + seed) % 4],
        notes: (0..PASSES as usize)
            .map(|pass| of.notes[(i + seed + pass * 2) % of.notes.len()].into())
            .collect(),
    };
    let scores = findings.iter().flat_map(|of| {
        let runs = of.qualities.iter().enumerate();
        runs.filter_map(|(i, quality)| Some(score(of, i, (*quality)?)))
    });
    // Some benchmarks have fewer builds of each version.
    let scores = scores.filter(|s| experiment.runs.iter().any(|r| r.id == s.run));
    Review {
        state: ReviewState::Done,
        started: Some(started),
        seconds: 402.0,
        cost_usd: 1.86,
        passes: PASSES,
        sessions: PASSES,
        scores: scores.collect(),
        ..asked(experiment, reviewer)
    }
}

fn mark(quality: f64, lean: f64) -> f64 {
    (quality + lean).clamp(0.0, 100.0) / 10.0
}
