//! What is counted: how far a benchmark is, how long one can take, the averages of a version, and the ranking.

use crate::{Experiment, Review, Reviewer, Run, State, Version};

/// The share of quality in a score when none is said; the rest is speed.
pub const QUALITY_SHARE: f32 = 0.75;

/// The place of one version in a review.
#[derive(Clone, Debug, PartialEq)]
pub struct Rank {
    /// The id of the version.
    pub version: String,
    /// 0 to 100: the mean over its runs, a failed one counting 0.
    pub quality: f64,
    /// The average time of its builds.
    pub seconds: f64,
    /// 0 to 100: the fastest version's time against this one's.
    pub speed: f64,
    /// 0 to 100: quality and speed by their shares.
    pub score: f64,
    /// From 1.
    pub place: u32,
    /// The gap to the one ranked just above is smaller than what the reviews can tell apart.
    pub close: bool,
}

/// The versions of an experiment by a finished review of it, the best first; empty while the review is not done.
/// `quality_share` is 0 to 1.
pub fn ranking(experiment: &Experiment, review: &Review, quality_share: f32) -> Vec<Rank> {
    todo!(
        "{} {} {quality_share} {}",
        experiment.id,
        review.id,
        QUALITY_SHARE
    )
}

/// Whether the reviewer may favour its own work: its model is one of the compared ones, and they are not all the same.
pub fn may_favour_own(versions: &[Version], reviewer: &Reviewer) -> bool {
    // `claude-x[1m]` is the same model as `claude-x`.
    let plain = |model: &str| model.split('[').next().unwrap_or_default().to_string();
    let own = plain(&reviewer.model);
    let models: Vec<String> = versions.iter().map(|v| plain(&v.model)).collect();
    models.contains(&own) && models.iter().any(|m| m != &models[0])
}

/// Every version is built `repeats` times, `parallel` builds at once, and each may use its whole time.
pub fn longest_minutes(builds: u32, parallel: u32, minutes: u32) -> u32 {
    builds.div_ceil(parallel.max(1)) * minutes
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Counts {
    pub done: usize,
    pub failed: usize,
    pub building: usize,
    pub all: usize,
}

impl Counts {
    pub fn of(experiment: &Experiment) -> Self {
        let count = |state| {
            experiment
                .runs
                .iter()
                .filter(|r| r.outcome.state == state)
                .count()
        };
        Self {
            done: count(State::Done),
            failed: count(State::Failed),
            building: count(State::Building),
            all: experiment.runs.len(),
        }
    }

    pub fn is_finished(self) -> bool {
        self.done + self.failed == self.all
    }

    /// 0 to 1.
    pub fn share(self) -> f32 {
        (self.done + self.failed) as f32 / self.all.max(1) as f32
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Times {
    pub average: f64,
    pub fastest: f64,
    pub slowest: f64,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Averages {
    pub done: usize,
    pub failed: usize,
    /// Of the builds that ended, also those that failed; waiting ones and those at work do not count.
    pub time: Option<Times>,
    pub cost: Option<f64>,
    /// Of the results.
    pub triangles: Option<f64>,
}

fn mean(values: &[f64]) -> Option<f64> {
    (!values.is_empty()).then(|| values.iter().sum::<f64>() / values.len() as f64)
}

pub fn averages(experiment: &Experiment, version: &str) -> Averages {
    let runs: Vec<&Run> = experiment
        .runs
        .iter()
        .filter(|r| r.version == version)
        .collect();
    let count = |state| runs.iter().filter(|r| r.outcome.state == state).count();
    let ended: Vec<_> = runs
        .iter()
        .map(|r| &r.outcome)
        .filter(|o| !matches!(o.state, State::Waiting | State::Building))
        .collect();
    let seconds: Vec<_> = ended.iter().map(|o| o.seconds).collect();
    let costs: Vec<_> = ended.iter().map(|o| o.cost_usd).collect();
    let results = ended.iter().filter(|o| o.state == State::Done);
    let triangles: Vec<_> = results
        .filter_map(|o| o.checks.as_ref())
        .map(|c| f64::from(c.triangles))
        .collect();
    Averages {
        done: count(State::Done),
        failed: count(State::Failed),
        time: mean(&seconds).map(|average| Times {
            average,
            fastest: seconds.iter().copied().fold(f64::MAX, f64::min),
            slowest: seconds.iter().copied().fold(0.0, f64::max),
        }),
        cost: mean(&costs),
        triangles: mean(&triangles),
    }
}

#[cfg(test)]
mod tests {
    use crate::{Case, Checks, Outcome};

    use super::*;

    fn run(
        version: &str,
        state: State,
        seconds: f64,
        cost_usd: f64,
        triangles: Option<u32>,
    ) -> Run {
        Run {
            id: String::new(),
            version: version.into(),
            number: 1,
            dir: "".into(),
            outcome: Outcome {
                state,
                seconds,
                cost_usd,
                checks: triangles.map(|triangles| Checks {
                    triangles,
                    ..Checks::default()
                }),
                ..Outcome::default()
            },
        }
    }

    #[test]
    fn the_longest_time_counts_rounds_of_builds() {
        assert_eq!(longest_minutes(15, 2, 30), 8 * 30);
        assert_eq!(longest_minutes(4, 4, 30), 30);
        assert_eq!(longest_minutes(5, 4, 20), 2 * 20);
        assert_eq!(longest_minutes(0, 2, 30), 0);
    }

    #[test]
    fn averages_leave_out_what_waits_or_builds() {
        let experiment = Experiment {
            id: "e".into(),
            title: "e".into(),
            created: 0,
            by: String::new(),
            parallel: 1,
            case: Case {
                id: "c".into(),
                title: "c".into(),
                minutes: 30,
                views: vec![],
            },
            versions: vec![],
            runs: vec![
                run("a", State::Done, 100.0, 1.0, Some(1000)),
                run("a", State::Failed, 300.0, 3.0, None),
                run("a", State::Waiting, 0.0, 0.0, None),
                run("a", State::Building, 0.0, 0.0, None),
                run("b", State::Done, 900.0, 9.0, Some(9000)),
                run("c", State::Waiting, 0.0, 0.0, None),
            ],
            case_dir: "".into(),
            reviews: vec![],
        };
        let times = Times {
            average: 200.0,
            fastest: 100.0,
            slowest: 300.0,
        };
        let a = Averages {
            done: 1,
            failed: 1,
            time: Some(times),
            cost: Some(2.0),
            triangles: Some(1000.0),
        };
        assert_eq!(averages(&experiment, "a"), a);
        assert_eq!(averages(&experiment, "c"), Averages::default());
    }
}
