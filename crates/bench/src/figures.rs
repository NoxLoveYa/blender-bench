//! What is counted: how far a benchmark is, how long one can take, the averages of a version, and the ranking.

use std::cmp::Ordering;

use crate::{Experiment, Judgement, PASSES, Review, ReviewState, Reviewer, Run, State, Version};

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
    /// 0 to 100: the fastest version's time against this one's; 0 when all its builds failed.
    pub speed: f64,
    /// 0 to 100: quality and speed by their shares.
    pub score: f64,
    /// From 1.
    pub place: u32,
    /// The gap to the one ranked just above is smaller than what the reviews can tell apart.
    pub close: bool,
}

/// Scores closer than this are never told apart.
const CLOSE: f64 = 2.0;
/// The standard deviation of three normal values is their range divided by this.
const RANGE_OF_THREE: f64 = 1.693;

/// Without the dust of adding up floating numbers.
pub(crate) fn round(value: f64) -> f64 {
    (value * 1000.0).round() / 1000.0
}

/// Whether anything of the version counts: a run that was left out does not.
fn counts(experiment: &Experiment, version: &str) -> bool {
    let mut runs = experiment.runs.iter();
    runs.any(|r| r.version == version && r.outcome.state != State::LeftOut)
}

/// The versions that are compared: not one whose every build was left out.
pub fn compared(experiment: &Experiment) -> Vec<Version> {
    let versions = experiment.versions.iter();
    versions
        .filter(|v| counts(experiment, &v.id))
        .cloned()
        .collect()
}

/// The quality of one version, and the variance of that mean from how far its runs and the passes are apart.
fn quality_of(experiment: &Experiment, review: &Review, version: &str) -> (f64, f64) {
    let (mut qualities, mut passes) = (Vec::new(), Vec::new());
    let runs = experiment.runs.iter().filter(|r| r.version == version);
    for run in runs.filter(|r| r.outcome.state != State::LeftOut) {
        // A failed run has no score.
        let score = review.scores.iter().find(|s| s.run == run.id);
        qualities.push(score.map_or(0.0, |s| s.quality));
        let deviation = score.map_or(0.0, |s| s.spread) / RANGE_OF_THREE;
        passes.push(deviation * deviation / f64::from(PASSES));
    }
    let Some(quality) = mean(&qualities) else {
        return (0.0, 0.0);
    };
    let n = qualities.len() as f64;
    let between = if qualities.len() < 2 {
        0.0
    } else {
        qualities.iter().map(|q| (q - quality).powi(2)).sum::<f64>() / (n - 1.0)
    };
    (quality, between.max(mean(&passes).unwrap_or(0.0)) / n)
}

/// The versions of an experiment by a finished review of it, the best first; empty while the review is not done.
/// `quality_share` is 0 to 1. A version with all its runs left out is not among them.
pub fn ranking(experiment: &Experiment, review: &Review, quality_share: f32) -> Vec<Rank> {
    if review.state != ReviewState::Done {
        return Vec::new();
    }
    let share = f64::from(quality_share.clamp(0.0, 1.0));
    let versions: Vec<&Version> = experiment
        .versions
        .iter()
        .filter(|v| counts(experiment, &v.id))
        .collect();
    let times: Vec<f64> = versions
        .iter()
        .map(|v| averages(experiment, &v.id).time.map_or(0.0, |t| t.average))
        .collect();
    // A version that made nothing was not fast.
    let made = |version: &Version| {
        let done = |r: &Run| r.version == version.id && r.outcome.state == State::Done;
        experiment.runs.iter().any(done)
    };
    let fastest = versions
        .iter()
        .zip(&times)
        .filter(|&(version, &t)| t > 0.0 && made(version))
        .map(|(_, &t)| t)
        .fold(f64::MAX, f64::min);
    let mut ranked: Vec<(Rank, f64)> = versions
        .into_iter()
        .zip(times)
        .map(|(version, seconds)| {
            let (quality, variance) = quality_of(experiment, review, &version.id);
            let speed = if !made(version) {
                0.0
            } else if seconds > 0.0 {
                100.0 * fastest / seconds
            } else {
                100.0
            };
            let rank = Rank {
                version: version.id.clone(),
                quality: round(quality),
                seconds: round(seconds),
                speed: round(speed),
                score: round(share * quality + (1.0 - share) * speed),
                place: 0,
                close: false,
            };
            (rank, variance)
        })
        .collect();
    ranked.sort_by(|(a, _), (b, _)| b.score.total_cmp(&a.score));
    for i in 0..ranked.len() {
        let mut place = i as u32 + 1;
        let mut close = false;
        if i > 0 {
            let (above, variance) = &ranked[i - 1];
            let gap = above.score - ranked[i].0.score;
            let noise = share * (variance + ranked[i].1).sqrt();
            close = gap < CLOSE.max(noise);
            if gap == 0.0 {
                place = above.place;
            }
        }
        (ranked[i].0.place, ranked[i].0.close) = (place, close);
    }
    ranked.into_iter().map(|(rank, _)| rank).collect()
}

/// The place of one version in the owner's ranking. It stands beside `Rank`, the model's: the two are never mixed.
#[derive(Clone, Debug, PartialEq)]
pub struct HumanRank {
    /// The id of the version.
    pub version: String,
    /// 0 to 100: the share of the comparisons that its results won against results of other versions, a tie counting
    /// half. 50 when there is nothing to compare with.
    pub wins: f64,
    /// The mean of the grades of its results, a failed run counting 0; 0 to 10. None for a judgement without grades,
    /// and while none of its runs is graded or failed.
    pub mean_grade: Option<f64>,
    /// From 1; equal mean grades and equal wins share one.
    pub place: u32,
}

/// The versions by the owner's grades, or by their order in a judgement without grades, the best first; empty while
/// there is neither. With grades the higher mean goes first and the wins break a tie. A failed run loses against
/// every run with pictures and ties with the other failed ones. A run that was left out counts nowhere, and a
/// version with no other has no place.
pub fn human_ranking(experiment: &Experiment, judgement: &Judgement) -> Vec<HumanRank> {
    let graded = !judgement.grades.is_empty();
    // From the grades themselves, so that it also holds before the store derived the order from them.
    let order = if graded {
        judgement.order_of_grades()
    } else {
        judgement.order.clone()
    };
    if order.is_empty() {
        return Vec::new();
    }
    let mean_grade = |version: &str| {
        let runs = experiment.runs.iter().filter(|r| r.version == version);
        let grades: Vec<f64> = runs
            .filter_map(|run| match run.outcome.state {
                State::Done => judgement.grade(&run.id).map(f64::from),
                State::Failed => Some(0.0),
                _ => None,
            })
            .collect();
        mean(&grades).filter(|_| graded).map(round)
    };
    // Version and standing of each result: the lower, the better.
    let results: Vec<(&str, usize)> = experiment
        .runs
        .iter()
        .filter_map(|run| {
            let standing = match run.outcome.state {
                State::Done => order
                    .iter()
                    .position(|tie| tie.contains(&run.id))
                    .unwrap_or(order.len()),
                State::Failed => order.len() + 1,
                _ => return None,
            };
            Some((run.version.as_str(), standing))
        })
        .collect();
    let mut ranked: Vec<HumanRank> = experiment
        .versions
        .iter()
        .filter(|version| counts(experiment, &version.id))
        .map(|version| {
            let (own, others): (Vec<_>, Vec<_>) =
                results.iter().partition(|(v, _)| *v == version.id);
            let (mut halves, mut comparisons) = (0, 0);
            for (_, standing) in &own {
                for (_, other) in &others {
                    halves += match standing.cmp(other) {
                        Ordering::Less => 2,
                        Ordering::Equal => 1,
                        Ordering::Greater => 0,
                    };
                    comparisons += 1;
                }
            }
            let wins = if comparisons == 0 {
                50.0
            } else {
                round(50.0 * f64::from(halves) / f64::from(comparisons))
            };
            HumanRank {
                version: version.id.clone(),
                wins,
                mean_grade: mean_grade(&version.id),
                place: 0,
            }
        })
        .collect();
    // Without grades every mean is None, so the wins alone decide. With them, a version without a mean goes last.
    ranked.sort_by(|a, b| {
        let means = b.mean_grade.partial_cmp(&a.mean_grade);
        means
            .unwrap_or(Ordering::Equal)
            .then(b.wins.total_cmp(&a.wins))
    });
    for i in 0..ranked.len() {
        let is_tied = i > 0
            && ranked[i - 1].mean_grade == ranked[i].mean_grade
            && ranked[i - 1].wins == ranked[i].wins;
        ranked[i].place = if is_tied {
            ranked[i - 1].place
        } else {
            i as u32 + 1
        };
    }
    ranked
}

/// Whether the reviewer may favour its own work: its model is one of the compared ones, and they are not all the same.
/// Of a benchmark that is there, `versions` are those `compared`.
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
    pub left_out: usize,
    pub building: usize,
    /// Built, and still without their pictures, which come once no build is left.
    pub built: usize,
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
            left_out: count(State::LeftOut),
            building: count(State::Building),
            built: count(State::Built) + count(State::Photographing),
            all: experiment.runs.len(),
        }
    }

    pub fn is_finished(self) -> bool {
        self.done + self.failed + self.left_out == self.all
    }

    /// 0 to 1: how many builds are over, with or without their pictures.
    pub fn share(self) -> f32 {
        (self.done + self.built + self.failed + self.left_out) as f32 / self.all.max(1) as f32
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
    /// The ended builds whose cost is known, which alone `cost` is of, and all that ended.
    pub cost_known: usize,
    pub ended: usize,
    /// Of the results.
    pub triangles: Option<f64>,
    /// Of the ended builds that say it.
    pub cached: Option<f64>,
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
        .filter(|o| !matches!(o.state, State::Waiting | State::Building | State::LeftOut))
        .collect();
    let seconds: Vec<_> = ended.iter().map(|o| o.seconds).collect();
    // 0 is unknown: it would make a version look cheaper.
    let costs: Vec<_> = ended
        .iter()
        .map(|o| o.cost_usd)
        .filter(|&c| c > 0.0)
        .collect();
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
        cost_known: costs.len(),
        ended: ended.len(),
        triangles: mean(&triangles),
        cached: mean(&ended.iter().filter_map(|o| o.cached).collect::<Vec<_>>()),
    }
}

#[cfg(test)]
mod tests {
    use crate::{Case, Checks, Grade, Outcome, Score};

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
                // 0 is an unknown cost, not a free build.
                run("d", State::Done, 100.0, 4.0, None),
                run("d", State::Done, 100.0, 0.0, None),
                run("e", State::Done, 100.0, 0.0, None),
            ],
            case_dir: "".into(),
            reviews: vec![],
            human_first: false,
            mixed: false,
            judgement: None,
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
            cost_known: 2,
            ended: 2,
            triangles: Some(1000.0),
            cached: None,
        };
        assert_eq!(averages(&experiment, "a"), a);
        assert_eq!(averages(&experiment, "c"), Averages::default());
        let d = averages(&experiment, "d");
        assert_eq!((d.cost, d.cost_known, d.ended), (Some(4.0), 1, 2));
        assert_eq!(averages(&experiment, "e").cost, None);
    }

    /// Version, seconds, and quality and spread; None: it failed.
    type Given = (&'static str, f64, Option<(f64, f64)>);

    /// Versions `a` and `b`. Each run is one `Given`.
    fn reviewed(runs: &[Given]) -> (Experiment, Review) {
        let mut review = Review {
            id: "review-1".into(),
            reviewer: Reviewer::default(),
            by: String::new(),
            state: ReviewState::Done,
            reason: String::new(),
            started: None,
            seconds: 0.0,
            cost_usd: 0.0,
            passes: PASSES,
            sessions: PASSES,
            scores: vec![],
        };
        let mut experiment = Experiment {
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
            versions: ["a", "b"]
                .map(|id| Version {
                    id: id.into(),
                    title: id.into(),
                    model: "claude-opus-5-6".into(),
                    effort: "medium".into(),
                    skills: crate::Skills::None,
                })
                .into(),
            runs: vec![],
            case_dir: "".into(),
            reviews: vec![],
            human_first: false,
            mixed: false,
            judgement: None,
        };
        for (i, &(version, seconds, score)) in runs.iter().enumerate() {
            let state = score.map_or(State::Failed, |_| State::Done);
            let mut one = run(version, state, seconds, 0.0, None);
            one.id = i.to_string();
            if let Some((quality, spread)) = score {
                review.scores.push(Score {
                    run: one.id.clone(),
                    shape: 0.0,
                    joins: 0.0,
                    materials: 0.0,
                    details: 0.0,
                    quality,
                    spread,
                    notes: vec![],
                });
            }
            experiment.runs.push(one);
        }
        (experiment, review)
    }

    /// Version, place, quality, speed, score, close.
    type Row = (String, u32, f64, f64, f64, bool);

    fn rows(runs: &[Given]) -> Vec<Row> {
        let (experiment, review) = reviewed(runs);
        ranking(&experiment, &review, QUALITY_SHARE)
            .into_iter()
            .map(|r| (r.version, r.place, r.quality, r.speed, r.score, r.close))
            .collect()
    }

    fn row(version: &str, place: u32, quality: f64, speed: f64, score: f64, close: bool) -> Row {
        (version.into(), place, quality, speed, score, close)
    }

    #[test]
    fn a_ranking_by_hand() {
        // `b` has a failed run, which counts 0. The runs are so far apart that 10 points say nothing:
        // variances 50 / 2 and 4050 / 2, so 0.75 * sqrt(2050) = 34.
        let runs = [
            ("a", 100.0, Some((80.0, 6.0))),
            ("a", 300.0, Some((70.0, 3.0))),
            ("b", 100.0, Some((90.0, 0.0))),
            ("b", 100.0, None),
        ];
        assert_eq!(
            rows(&runs),
            [
                row("a", 1, 75.0, 50.0, 68.75, false),
                row("b", 2, 45.0, 100.0, 58.75, true),
            ]
        );
        let (experiment, review) = reviewed(&runs);
        // By speed alone, and by quality alone.
        assert_eq!(ranking(&experiment, &review, 0.0)[0].version, "b");
        assert_eq!(ranking(&experiment, &review, 1.0)[0].score, 75.0);
        let mut unfinished = review;
        unfinished.state = ReviewState::Reviewing;
        assert!(ranking(&experiment, &unfinished, 0.75).is_empty());
    }

    #[test]
    fn one_run_per_version_is_close_by_the_passes() {
        let second = |first_spread, quality| {
            rows(&[
                ("a", 100.0, Some((80.0, first_spread))),
                ("b", 100.0, Some((quality, 0.0))),
            ])[1]
                .clone()
        };
        // Below the 2 points that are never told apart.
        assert_eq!(second(0.0, 78.0), row("b", 2, 78.0, 100.0, 83.5, true));
        assert_eq!(second(0.0, 75.0), row("b", 2, 75.0, 100.0, 81.25, false));
        // The passes on `a` are 16.93 apart: 0.75 * sqrt(10² / 3) = 4.3, more than the 3.75 between them.
        assert_eq!(second(16.93, 75.0), row("b", 2, 75.0, 100.0, 81.25, true));
    }

    #[test]
    fn a_version_that_made_nothing_gets_no_speed() {
        // `b` failed fast: neither points for it, nor is `a` measured against it.
        assert_eq!(
            rows(&[("b", 10.0, None), ("a", 40.0, Some((60.0, 0.0)))]),
            [
                row("a", 1, 60.0, 100.0, 70.0, false),
                row("b", 2, 0.0, 0.0, 0.0, false),
            ]
        );
        assert_eq!(
            rows(&[("a", 40.0, None), ("b", 10.0, None)]),
            [
                row("a", 1, 0.0, 0.0, 0.0, false),
                row("b", 1, 0.0, 0.0, 0.0, true),
            ]
        );
    }

    /// Versions `a`, `b`, `c`: of each run its version and whether it has pictures, its id being its index.
    fn judged(
        versions: &[&str],
        runs: &[(&str, bool)],
        order: &[&[usize]],
    ) -> Vec<(String, f64, u32)> {
        let (mut experiment, _) = reviewed(&[]);
        let template = experiment.versions[0].clone();
        experiment.versions = versions
            .iter()
            .map(|id| Version {
                id: (*id).into(),
                ..template.clone()
            })
            .collect();
        for (i, &(version, done)) in runs.iter().enumerate() {
            let state = if done { State::Done } else { State::Failed };
            let mut one = run(version, state, 1.0, 0.0, None);
            one.id = i.to_string();
            experiment.runs.push(one);
        }
        let judgement = Judgement {
            order: order
                .iter()
                .map(|tie| tie.iter().map(ToString::to_string).collect())
                .collect(),
            ..Judgement::default()
        };
        human_ranking(&experiment, &judgement)
            .into_iter()
            .map(|r| (r.version, r.wins, r.place))
            .collect()
    }

    /// Version, mean grade, wins, place.
    type Graded = (String, Option<f64>, f64, u32);

    /// Versions `a` and `b`: of each run its version, its state and its grade. The order is left to the grades.
    fn by_grades(runs: &[(&str, State, Option<u8>)]) -> Vec<Graded> {
        let (mut experiment, _) = reviewed(&[]);
        let mut judgement = Judgement::default();
        for (i, &(version, state, grade)) in runs.iter().enumerate() {
            let mut one = run(version, state, 1.0, 0.0, None);
            one.id = i.to_string();
            experiment.runs.push(one);
            if let Some(grade) = grade {
                judgement.labels.push(i.to_string());
                judgement.grades.push(Grade {
                    run: i.to_string(),
                    grade,
                });
            }
        }
        human_ranking(&experiment, &judgement)
            .into_iter()
            .map(|r| (r.version, r.mean_grade, r.wins, r.place))
            .collect()
    }

    fn mean_of(version: &str, mean: f64, wins: f64, place: u32) -> Graded {
        (version.into(), Some(mean), wins, place)
    }

    #[test]
    fn grades_rank_by_the_mean_and_then_by_the_wins() {
        let done = |version, grade| (version, State::Done, Some(grade));
        // `a` wins 6 of 9 comparisons, but `b` has the higher mean.
        let runs = [
            done("a", 10),
            done("a", 10),
            done("a", 1),
            done("b", 8),
            done("b", 8),
            done("b", 8),
        ];
        assert_eq!(
            by_grades(&runs),
            [mean_of("b", 8.0, 33.333, 1), mean_of("a", 7.0, 66.667, 2)]
        );
        // The same means: the wins tell them apart.
        let runs = [
            done("b", 7),
            done("b", 7),
            done("b", 7),
            done("a", 10),
            done("a", 10),
            done("a", 1),
        ];
        assert_eq!(
            by_grades(&runs),
            [mean_of("a", 7.0, 66.667, 1), mean_of("b", 7.0, 33.333, 2)]
        );
        // The same means and wins share a place.
        let runs = [done("a", 8), done("a", 6), done("b", 7), done("b", 7)];
        assert_eq!(
            by_grades(&runs),
            [mean_of("a", 7.0, 50.0, 1), mean_of("b", 7.0, 50.0, 1)]
        );
    }

    #[test]
    fn a_failed_run_counts_0_in_the_mean_grade_and_a_left_out_one_nothing() {
        let done = |version, grade| (version, State::Done, Some(grade));
        // One good result does not carry a version whose other build failed.
        let runs = [
            done("a", 9),
            ("a", State::Failed, None),
            done("b", 5),
            ("b", State::LeftOut, None),
        ];
        assert_eq!(
            by_grades(&runs),
            [mean_of("b", 5.0, 50.0, 1), mean_of("a", 4.5, 50.0, 2)]
        );
        // All builds failed.
        let runs = [("a", State::Failed, None), done("b", 1)];
        assert_eq!(
            by_grades(&runs),
            [mean_of("b", 1.0, 100.0, 1), mean_of("a", 0.0, 0.0, 2)]
        );
    }

    #[test]
    fn a_left_out_run_counts_for_nothing() {
        // `b` has one result and one run left out, `c` nothing but one left out.
        let runs = [
            ("a", 100.0, Some((80.0, 0.0))),
            ("b", 100.0, Some((60.0, 0.0))),
            ("b", 100.0, None),
            ("c", 100.0, None),
        ];
        let (mut experiment, review) = reviewed(&runs);
        let third = experiment.versions[0].clone();
        experiment.versions.push(Version {
            id: "c".into(),
            ..third
        });
        for run in &mut experiment.runs[2..] {
            run.outcome.state = State::LeftOut;
        }
        let ranked: Vec<_> = ranking(&experiment, &review, 1.0)
            .into_iter()
            .map(|r| (r.version, r.quality))
            .collect();
        assert_eq!(ranked, [("a".into(), 80.0), ("b".into(), 60.0)]);
        let judgement = Judgement {
            order: vec![vec!["0".into()]],
            ..Judgement::default()
        };
        let owner: Vec<_> = human_ranking(&experiment, &judgement)
            .into_iter()
            .map(|r| (r.version, r.wins))
            .collect();
        assert_eq!(owner, [("a".into(), 100.0), ("b".into(), 0.0)]);
        for run in &mut experiment.runs {
            run.outcome.state = State::LeftOut;
        }
        assert!(ranking(&experiment, &review, 1.0).is_empty());
        assert!(human_ranking(&experiment, &judgement).is_empty());
    }

    #[test]
    fn a_reviewer_favours_no_version_that_is_left_out() {
        let runs = [("a", 100.0, None), ("b", 100.0, None), ("b", 100.0, None)];
        let (mut experiment, _) = reviewed(&runs);
        experiment.versions[1].model = "claude-sonnet-5-6".into();
        let reviewer = |model: &str| Reviewer {
            model: model.into(),
            ..Reviewer::default()
        };
        let warned = |experiment: &Experiment| {
            ["claude-opus-5-6", "claude-sonnet-5-6"]
                .map(|model| may_favour_own(&compared(experiment), &reviewer(model)))
        };
        // One of two builds left out: its version still counts.
        experiment.runs[1].outcome.state = State::LeftOut;
        assert_eq!(warned(&experiment), [true, true]);
        // Neither Opus, which is alone now, nor Sonnet, which is out.
        experiment.runs[2].outcome.state = State::LeftOut;
        assert_eq!(warned(&experiment), [false, false]);
    }

    fn won(version: &str, wins: f64, place: u32) -> (String, f64, u32) {
        (version.into(), wins, place)
    }

    #[test]
    fn a_favourite_alone_ranks_it_first_and_the_rest_together() {
        let runs = [("a", true), ("b", true), ("c", true)];
        // `b` beats both; `a` and `c` lose to it and tie with each other: half of one of two.
        assert_eq!(
            judged(&["a", "b", "c"], &runs, &[&[1]]),
            [won("b", 100.0, 1), won("a", 25.0, 2), won("c", 25.0, 2)]
        );
        assert!(judged(&["a", "b", "c"], &runs, &[]).is_empty());
    }

    #[test]
    fn a_tie_counts_half() {
        // a: 0 and 2, b: 1 and 3. 0 ties 1 and beats 3 (1.5), 2 loses to 1 and beats 3 (1): 2.5 of 4.
        let runs = [("a", true), ("b", true), ("a", true), ("b", true)];
        assert_eq!(
            judged(&["a", "b"], &runs, &[&[0, 1], &[2], &[3]]),
            [won("a", 62.5, 1), won("b", 37.5, 2)]
        );
        // Nothing to compare with.
        assert_eq!(judged(&["a"], &[("a", true)], &[&[0]]), [won("a", 50.0, 1)]);
    }

    #[test]
    fn a_failed_run_loses_to_all_with_pictures_and_ties_with_failed_ones() {
        // a: one result and one failure; b: two failures. 0 beats both (2), 1 ties both (1): 3 of 4.
        let runs = [("a", true), ("a", false), ("b", false), ("b", false)];
        assert_eq!(
            judged(&["a", "b"], &runs, &[&[0]]),
            [won("a", 75.0, 1), won("b", 25.0, 2)]
        );
        // The favourite's version failed once, the other never: 2 of 4 each. A result left out beats a failed run.
        let runs = [("a", true), ("a", false), ("b", true), ("b", true)];
        assert_eq!(
            judged(&["a", "b"], &runs, &[&[0]]),
            [won("a", 50.0, 1), won("b", 50.0, 1)]
        );
    }
}
