//! What the reviews of a benchmark mean for the window: which one counts, which one is under way, and who leads.

use bench::figures::{Counts, QUALITY_SHARE, Rank, ranking};
use bench::{Experiment, Review, ReviewState, Score};

/// The newest finished one.
pub fn newest(experiment: &Experiment) -> Option<&Review> {
    let mut reviews = experiment.reviews.iter().rev();
    reviews.find(|r| r.state == ReviewState::Done)
}

/// The one that is not finished: the one at work, else the one asked for last.
pub fn pending(experiment: &Experiment) -> Option<&Review> {
    let reviews = &experiment.reviews;
    let at_work = reviews.iter().find(|r| r.state == ReviewState::Reviewing);
    at_work.or_else(|| {
        let mut reviews = reviews.iter().rev();
        reviews.find(|r| r.state == ReviewState::Waiting)
    })
}

/// Whether "Continue" has something to do.
pub fn is_unfinished(experiment: &Experiment) -> bool {
    !Counts::of(experiment).is_finished() || pending(experiment).is_some()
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
    let ranks = ranking(experiment, newest(experiment)?, QUALITY_SHARE);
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
