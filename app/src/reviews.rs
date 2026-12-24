//! What the reviews of a benchmark mean for the window: which one counts, which one is under way, and who leads.

use bench::figures::{Counts, HumanRank, QUALITY_SHARE, Rank, human_ranking, ranking};
use bench::{Experiment, Judgement, Outcome, Review, ReviewState, Score, State};

/// The newest finished one.
pub fn newest(experiment: &Experiment) -> Option<&Review> {
    let mut reviews = experiment.reviews.iter().rev();
    reviews.find(|r| r.state == ReviewState::Done)
}

/// It may take no more sessions, and has no result. One at work may be in its last session.
pub fn is_spent(review: &Review, running: bool) -> bool {
    review.is_spent() && !(running && review.state == ReviewState::Reviewing)
}

/// The one that is not finished: the one at work, else the one asked for last. A spent one counts only until another is
/// asked for.
pub fn pending(experiment: &Experiment, running: bool) -> Option<&Review> {
    let reviews = &experiment.reviews;
    let is_open = |r: &&Review| r.state != ReviewState::Done && !is_spent(r, running);
    let mut open = reviews.iter().filter(is_open);
    open.find(|r| r.state == ReviewState::Reviewing)
        .or_else(|| reviews.iter().rev().find(is_open))
        .or_else(|| reviews.last().filter(|r| is_spent(r, running)))
}

/// Nothing of it is done yet, and nothing went wrong: it was asked for before the builds ended.
pub fn is_new(review: &Review) -> bool {
    review.started.is_none() && review.reason.is_empty()
}

/// It was cut off and cannot go on: the user has it built again or leaves it out, or nobody does.
pub fn is_lost(outcome: &Outcome) -> bool {
    outcome.state == State::Waiting && outcome.lost
}

/// How many builds are lost.
pub fn lost(experiment: &Experiment) -> usize {
    let outcomes = experiment.runs.iter().map(|r| &r.outcome);
    outcomes.filter(|o| is_lost(o)).count()
}

/// Whether "Continue" has something to do.
pub fn can_continue(experiment: &Experiment) -> bool {
    let counts = Counts::of(experiment);
    if counts.is_finished() {
        pending(experiment, false).is_some_and(|r| !is_spent(r, false))
    } else {
        ended(counts) + lost(experiment) < counts.all
    }
}

/// How many builds have an end, whichever.
pub fn ended(counts: Counts) -> usize {
    counts.done + counts.failed + counts.left_out
}

/// Its time and cost are known and count.
pub fn counts(outcome: &Outcome) -> bool {
    !matches!(
        outcome.state,
        State::Waiting | State::Building | State::LeftOut
    )
}

/// How many builds of a version are left out.
pub fn left_out(experiment: &Experiment, version: &str) -> usize {
    let runs = experiment.runs.iter().filter(|r| r.version == version);
    runs.filter(|r| r.outcome.state == State::LeftOut).count()
}

/// Every build of this version is left out: there is nothing to compare it by.
pub fn is_out(experiment: &Experiment, version: &str) -> bool {
    let mut runs = experiment.runs.iter().filter(|r| r.version == version);
    left_out(experiment, version) > 0 && runs.all(|r| r.outcome.state == State::LeftOut)
}

/// The versions by a review, without those that are out: they have no place, not even the last one.
pub fn ranks(experiment: &Experiment, review: &Review, share: f32) -> Vec<Rank> {
    let mut ranks = ranking(experiment, review, share);
    ranks.retain(|r| !is_out(experiment, &r.version));
    ranks
}

/// The same by the user's own order.
pub fn own_ranks(experiment: &Experiment, judgement: &Judgement) -> Vec<HumanRank> {
    let mut ranks = human_ranking(experiment, judgement);
    ranks.retain(|r| !is_out(experiment, &r.version));
    // One with nothing to compare counts as half won, which can be a place in the middle.
    for i in 0..ranks.len() {
        ranks[i].place = match i.checked_sub(1) {
            Some(above) if ranks[above].wins == ranks[i].wins => ranks[above].place,
            _ => i as u32 + 1,
        };
    }
    ranks
}

pub fn score<'a>(review: &'a Review, run: &str) -> Option<&'a Score> {
    review.scores.iter().find(|s| s.run == run)
}

/// How many share the first place: more than one is a tie.
pub fn leaders(ranks: &[Rank]) -> usize {
    let close = ranks.iter().skip(1).take_while(|r| r.close).count();
    ranks.len().min(1) + close
}

/// The place each one is shown with: those too close to call share it.
pub fn places(ranks: &[Rank]) -> Vec<u32> {
    let mut place = 0;
    let shared = |(i, rank): (usize, &Rank)| {
        if !rank.close || i == 0 {
            place = rank.place;
        }
        place
    };
    ranks.iter().enumerate().map(shared).collect()
}

/// For the list: "Best: Opus with skills". `None` without a finished review, or with nothing to compare.
pub fn outcome(experiment: &Experiment) -> Option<String> {
    let ranks = ranks(experiment, newest(experiment)?, QUALITY_SHARE);
    if ranks.len() < 2 {
        return None;
    }
    if leaders(&ranks) > 1 {
        return Some("Too close to call".into());
    }
    let mut versions = experiment.versions.iter();
    let best = versions.find(|v| v.id == ranks[0].version)?;
    Some(format!("Best: {}", best.title))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn those_too_close_to_call_share_a_place() {
        let ranks = |close: &[bool]| -> Vec<Rank> {
            let rank = |(i, close): (usize, &bool)| Rank {
                version: i.to_string(),
                quality: 0.0,
                seconds: 0.0,
                speed: 0.0,
                score: 0.0,
                place: i as u32 + 1,
                close: *close,
            };
            close.iter().enumerate().map(rank).collect()
        };
        for (close, shared, first) in [
            (&[][..], &[][..], 0),
            (&[false, false, true], &[1, 2, 2], 1),
            (&[false, true, true, false], &[1, 1, 1, 4], 3),
        ] {
            assert_eq!(places(&ranks(close)), shared);
            assert_eq!(leaders(&ranks(close)), first);
        }
    }
}
