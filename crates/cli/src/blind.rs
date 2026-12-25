//! What `bbench` says of why a benchmark does not go on, or why a command failed, while the names are hidden. The
//! engine names runs, versions, models, programs and files there, so none of its text is passed on: each is one of the
//! kinds here, in fixed words with what to do next. What the engine knows only as text is matched here and nowhere else.

use bench::{Experiment, Provider, Review, ReviewState, State, Store, figures};

use crate::report::Status;

/// Why something does not go on, the most pressing first. Of several it is the first of these that is told, as the
/// order of the runs, which is mixed, could tell which is which.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Cause {
    Lost,
    Spent,
    Program,
    Other,
    Stopped,
    Interrupted,
    ReviewLeft,
    Turn,
}

/// Ends every text of a trouble.
fn more(id: &str) -> String {
    format!("`bbench show {id}` says more, and may tell which version is which.")
}

fn told(cause: Cause, id: &str) -> String {
    let what = match cause {
        Cause::Lost => format!(
            "A build was cut off and needs a decision. Ask the owner: while nothing runs, they can build it again or \
             leave it out in the window (`bbench open {id}`), or you can with `bbench again` or `bbench leave-out`."
        ),
        Cause::Spent => format!(
            "A review used all its sessions without a result. `bbench review {id} --by <name>` asks for a new one, \
             only on the owner's word."
        ),
        Cause::Program => format!(
            "A program that builds or reviews cannot go on, such as for a login or a usage limit. Tell the owner; once \
             that is put right and nothing runs, `bbench continue {id}` goes on."
        ),
        Cause::Other => {
            format!(
                "Something else went wrong. Tell the owner; `bbench continue {id}` tries again."
            )
        }
        Cause::Stopped => format!("Stopped with `stop`. `bbench continue {id}` does what is left."),
        Cause::Interrupted => {
            format!("Its background process ended early. `bbench continue {id}` does what is left.")
        }
        Cause::ReviewLeft => format!("Only a review is left. `bbench continue {id}` does it."),
        Cause::Turn => format!("It waits its turn and starts by itself: `bbench wait {id}`."),
    };
    format!("{what} {}", more(id))
}

/// Of the reason of a run that waits or a review that is not done; none for one that says nothing is wrong.
fn cause(reason: &str) -> Option<Cause> {
    let halted = [Provider::Claude, Provider::OpenAi]
        .iter()
        .any(|provider| reason.starts_with(provider.program()));
    Some(match reason {
        "" | "Not begun yet" | "Not started yet" => return None,
        "Waits for a free place" | "Waits for the first answer of another build of its version" => {
            Cause::Turn
        }
        "Stopped" => Cause::Stopped,
        _ if reason.starts_with("Interrupted") => Cause::Interrupted,
        _ if halted || reason.starts_with("Not started: an earlier session of ") => Cause::Program,
        _ => Cause::Other,
    })
}

/// In place of `Status::reason`.
pub fn reason(experiment: &Experiment, status: &Status) -> String {
    let id = &experiment.id;
    match status.name {
        // Fixed words of `bbench`, the same for every benchmark.
        "waits-for-owner" => return status.reason.clone(),
        "running" if status.reason.is_empty() => return String::new(),
        "stopped" => return told(Cause::Stopped, id),
        _ => {}
    }
    let runs = experiment
        .runs
        .iter()
        .map(|r| &r.outcome)
        .filter(|o| matches!(o.state, State::Waiting | State::Built))
        .filter_map(|o| match o.lost {
            true => Some(Cause::Lost),
            false => cause(&o.reason),
        });
    let reviews = experiment
        .reviews
        .iter()
        .filter(|r| r.state != ReviewState::Done && !r.is_spent())
        .filter_map(|r| cause(&r.reason));
    match runs.chain(reviews).min() {
        Some(cause) => told(cause, id),
        None if status.running => String::new(),
        None if figures::Counts::of(experiment).is_finished() => told(Cause::ReviewLeft, id),
        None => told(Cause::Interrupted, id),
    }
}

/// In place of the reason of a review, which is `shown` when the names are.
pub fn review_reason(id: &str, review: &Review, shown: &str) -> String {
    let spent = review.is_spent() && shown == bench::spent_reason();
    let cause = spent.then_some(Cause::Spent).or_else(|| cause(shown));
    cause.map_or_else(String::new, |cause| told(cause, id))
}

/// The error of a command about the benchmark `id`, as it may be told: as it is when nothing is hidden.
pub fn error(store: &Store, id: &str, error: String) -> String {
    if !store.hides_names(id) {
        return error;
    }
    // Of what the caller gave, or of the benchmark alone.
    let own = error.starts_with("the effort is one of ")
        || error.starts_with('"') && error.contains("\" is not a full model id")
        || error.starts_with(&format!("\"{id}\" is not finished"));
    if own {
        return error;
    }
    let has = |part: &str| error.contains(part);
    let begins = |part: &str| error.starts_with(part);
    let review = if begins("No review of ") {
        "No review was started. "
    } else if has(" is asked for, but its start gave an error") {
        "A review is asked for, but its start failed. "
    } else {
        ""
    };
    // Before the programs: the paths in it can name their folders.
    let what = if has("what a removal set aside") || has("journal of a removal") {
        "A removal of it was cut short and is not undone yet. Close what has a file of it open and try again, and tell \
         the owner if it stays: the window says what is in the way."
            .into()
    } else if begins("It is unknown whether ") || begins("it is unknown whether ") {
        format!(
            "It is unknown whether it started: look with `bbench wait {id} --minutes 0` before you ask again."
        )
    } else if has("it was stopped while it started") {
        format!(
            "Stopped with `stop` while it started. `bbench continue {id}` only if it should run after all."
        )
    } else if has("already running") || has("cannot be changed while it runs") {
        format!(
            "Something works on it now: `bbench wait {id}` waits for it, `bbench stop {id}` ends it."
        )
    } else if has("did not stop within") || has("did not end within") {
        format!("Its processes did not end in time: `bbench stop {id}` tries again.")
    } else if has("has no run ") || has(" holds no session") {
        "That run cannot be built again or left out: only one that was cut off can.".into()
    } else if [Provider::Claude, Provider::OpenAi]
        .iter()
        .any(|provider| has(provider.program()))
    {
        return format!("{review}{}", told(Cause::Program, id));
    } else {
        "Something else went wrong, such as a file of it that cannot be read or changed. Try again, and tell the owner \
         if it stays."
            .into()
    };
    format!("{review}{what} {}", more(id))
}
