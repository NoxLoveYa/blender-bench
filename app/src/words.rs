//! What people read: times, money, names and states in words.

use bench::figures::{Counts, HumanRank, Rank};
use bench::{
    Experiment, MODELS, MOST_SESSIONS, Outcome, PASSES, Provider, Review, ReviewState, Reviewer,
    Run, Skills, State, Step, Version, View,
};

use crate::reviews;
use crate::watch::Damaged;

/// Where there is no number.
pub const NONE: &str = "-";

pub const EFFORTS: [(&str, &str); 5] = [
    ("Low", "low"),
    ("Medium", "medium"),
    ("High", "high"),
    ("Very high", "xhigh"),
    ("Highest", "max"),
];

/// "45 s", "12 min 40 s", "1 h 5 min".
pub fn duration(seconds: f64) -> String {
    let all = seconds.max(0.0).round() as u64;
    match (all / 3600, all / 60 % 60, all % 60) {
        (0, 0, s) => format!("{s} s"),
        (0, m, s) => format!("{m} min {s:02} s"),
        (h, m, _) => format!("{h} h {m:02} min"),
    }
}

/// "30 min", "4 h", "2 h 30 min".
pub fn minutes(all: u32) -> String {
    match (all / 60, all % 60) {
        (0, m) => format!("{m} min"),
        (h, 0) => format!("{h} h"),
        (h, m) => format!("{h} h {m} min"),
    }
}

pub fn money(usd: f64) -> String {
    format!("${usd:.2}")
}

/// Of one build. The engine stores 0 when it does not know the cost: no build is free.
pub fn cost(usd: f64) -> String {
    if usd > 0.0 { money(usd) } else { NONE.into() }
}

pub fn has_unknown_cost(experiment: &Experiment) -> bool {
    let mut outcomes = experiment.runs.iter().map(|r| &r.outcome);
    outcomes.any(|o| reviews::counts(o) && o.cost_usd <= 0.0)
}

/// "8,412"
pub fn number(value: f64) -> String {
    let digits = format!("{:.0}", value.max(0.0));
    let mut text = String::new();
    for (i, digit) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            text.push(',');
        }
        text.push(digit);
    }
    text
}

pub fn ago(seconds: u64) -> String {
    match seconds {
        0..60 => "Just now".into(),
        60..3600 => format!("{} min ago", seconds / 60),
        3600..86_400 => format!("{} h ago", seconds / 3600),
        86_400..172_800 => "Yesterday".into(),
        _ => format!("{} days ago", seconds / 86_400),
    }
}

pub fn builds(count: u32) -> String {
    if count == 1 {
        "1 build".into()
    } else {
        format!("{count} builds")
    }
}

/// "9 of 15 done, 3 failed, 1 left out"; "7 of 18 built" while results still wait for their pictures.
pub fn progress(counts: Counts) -> String {
    let (ready, how) = match counts.built {
        0 => (counts.done, "done"),
        built => (counts.done + built, "built"),
    };
    let done = format!("{ready} of {} {how}", counts.all);
    let parts = Some(done).into_iter();
    let parts: Vec<_> = parts
        .chain(not_done(counts.failed, counts.left_out))
        .collect();
    parts.join(", ")
}

/// Those that ended without a result: "1 failed", "1 left out".
fn not_done(failed: usize, left_out: usize) -> impl Iterator<Item = String> {
    let parts = [(failed, "failed"), (left_out, "left out")];
    let parts = parts.into_iter().filter(|(count, _)| *count > 0);
    parts.map(|(count, how)| format!("{count} {how}"))
}

pub fn state(state: State) -> &'static str {
    match state {
        State::Waiting => "Waiting",
        State::Building => "Building",
        State::Built => "Built, its pictures come next",
        State::Photographing => "Taking its pictures",
        State::Done => "Done",
        State::Failed => "Failed",
        State::LeftOut => "Left out",
    }
}

/// "3 benchmarks, 1 running, 1 damaged"
pub fn benchmarks(all: usize, running: usize, damaged: usize) -> String {
    let line = match (all, running) {
        (0, _) => String::new(),
        (1, 0) => "1 benchmark".into(),
        (_, 0) => format!("{all} benchmarks"),
        (1, _) => "1 benchmark, running".into(),
        _ => format!("{all} benchmarks, {running} running"),
    };
    match (all, damaged) {
        (_, 0) => line,
        (1, _) => format!("{line}, damaged"),
        _ => format!("{line}, {damaged} damaged"),
    }
}

/// What is wrong with a damaged one: "experiment.json cannot be read: EOF while parsing a value at line 1 column 0."
/// It does not say of which build or version the file is, as nobody knows whether that is hidden.
pub fn damage(damaged: &Damaged) -> String {
    let folder = damaged.folder.display().to_string();
    let error = damaged.error.strip_prefix(&folder);
    let error = error.map(|e| e.trim_start_matches(['\\', '/']));
    match error.and_then(|e| e.split_once(": ")) {
        // The name of the file stays as it is.
        Some((file, why)) => {
            let parts: Vec<_> = file.split(['\\', '/']).collect();
            let file = match parts.as_slice() {
                ["runs", _, file] => format!("{file} of a build"),
                ["versions", _, file] => format!("{file} of a version"),
                _ => file.into(),
            };
            format!("{file} cannot be read: {}.", why.trim_end_matches('.'))
        }
        // The engine quotes the name.
        None => "The name of its folder or one in experiment.json cannot be used.".into(),
    }
}

/// Of a benchmark the window can't open.
pub fn not_open(damaged: Option<&Damaged>) -> String {
    match damaged {
        Some(damaged) => format!("The files of {} are damaged.", damaged.id),
        None => "This benchmark is not there any more.".into(),
    }
}

// ---- What went wrong while names are hidden: what the engine says may tell them ----

macro_rules! failed {
    ($what:literal) => {
        concat!(
            $what,
            " Something else may have changed it first. Look at how it stands now, then try again."
        )
    };
}

pub const NOT_CONTINUED: &str = failed!("The benchmark did not go on.");
pub const NOT_BUILT_AGAIN: &str = failed!("The build was not built again.");
pub const NOT_LEFT_OUT: &str = failed!("The build was not left out.");
pub const NOT_STOPPED: &str = failed!("The benchmark was not stopped.");
pub const NOT_REVIEWED: &str = failed!("The review did not start.");

/// Before a benchmark is removed. It names no version.
pub fn remove(finished: bool) -> String {
    let gone = "Its results, pictures, ranking and notes are deleted for good and cannot be brought back. Its case and versions stay.";
    match finished {
        true => gone.into(),
        false => format!("{gone} Its unfinished builds can then not be continued."),
    }
}
pub const NOT_READ: &str =
    "Another program may hold one of its files. Go back and open the ranking again.";
/// After "Not saved: ".
pub const NOT_WRITTEN: &str =
    "the files of this benchmark cannot be changed now. Check that the disk is not full.";

/// The reason of a run that waits because the whole PC builds enough already.
const FREE_PLACE: &str = "Waits for a free place";

/// The reason of a run that lets another one of its version fill the prompt cache first.
const SAME_VERSION: &str = "Waits for the first answer of another build of its version";

pub fn waits_for_place(outcome: &Outcome) -> bool {
    outcome.state == State::Waiting && outcome.reason.trim_end_matches('.') == FREE_PLACE
}

/// It has no trouble: it goes on by itself.
fn waits_its_turn(outcome: &Outcome) -> bool {
    waits_for_place(outcome)
        || outcome.state == State::Waiting && outcome.reason.trim_end_matches('.') == SAME_VERSION
}

/// The programs that halted, each with its first reason: the builds of the other one go on.
fn halts(experiment: &Experiment) -> Vec<(&'static str, &str)> {
    // A lost one keeps its reason, and nothing goes on with it.
    let waiting = |o: &&Outcome| o.state == State::Waiting && !o.lost;
    [Provider::Claude, Provider::OpenAi]
        .iter()
        .filter_map(|provider| {
            // As `bench::agent` begins the reason.
            let program = provider.program();
            let mut outcomes = experiment.runs.iter().map(|r| &r.outcome).filter(waiting);
            let halted = outcomes.find(|o| o.reason.starts_with(program))?;
            Some((program, halted.reason.as_str()))
        })
        .collect()
}

/// "Codex halted"; "" when none did.
pub fn halted(experiment: &Experiment) -> String {
    let programs = list(halts(experiment).into_iter().map(|(program, _)| program));
    if programs.is_empty() {
        programs
    } else {
        format!("{programs} halted")
    }
}

/// The state of a run, and why. Only the build that came to a limit has the reason: those behind it are told here.
pub fn run_line(experiment: &Experiment, run: &Run, running: bool) -> String {
    let of = &run.outcome;
    if reviews::is_lost(of) {
        return if running {
            "Cut off. When the others have ended you can build it again or leave it out.".into()
        } else {
            "Cut off. It cannot go on where it was.".into()
        };
    }
    if of.state == State::Waiting && (of.reason.is_empty() || waits_its_turn(of)) {
        let version = experiment.versions.iter().find(|v| v.id == run.version);
        let program = version
            .and_then(|v| Provider::of(&v.model))
            .map(Provider::program);
        let mut halts = halts(experiment).into_iter();
        if let Some((program, _)) = halts.find(|(halted, _)| Some(*halted) == program) {
            return if running {
                format!("{program} halted. Continue when the other builds have ended.")
            } else {
                format!("{program} halted. Continue goes on with it.")
            };
        }
    }
    outcome(of)
}

/// "by blender-agent"; "" for one of the user.
pub fn by(experiment: &Experiment) -> String {
    if experiment.by.is_empty() {
        String::new()
    } else {
        format!("by {}", experiment.by)
    }
}

/// The title of the case, unless the benchmark has the same one.
pub fn other_case(experiment: &Experiment) -> Option<&str> {
    let case = experiment.case.title.trim();
    (case.to_lowercase() != experiment.title.trim().to_lowercase()).then_some(case)
}

/// Under the title of an open benchmark: how far it is, why it does not go on, and whose it is. A narrow head cuts the
/// end.
pub fn benchmark_line(experiment: &Experiment, running: bool) -> String {
    if experiment.hides_names() {
        return hidden_line(experiment, running);
    }
    let how = how_far(experiment, running);
    let (case, by) = (other_case(experiment).unwrap_or_default(), by(experiment));
    let whose: Vec<_> = [case, &by].into_iter().filter(|p| !p.is_empty()).collect();
    if whose.is_empty() {
        return how;
    }
    format!("{} {}", sentence(&how), capital(&whose.join(", ")))
}

fn how_far(experiment: &Experiment, running: bool) -> String {
    let counts = Counts::of(experiment);
    let line = progress(counts);
    if counts.is_finished() {
        // The builds are done: what is left is a review.
        let review = reviews::pending(experiment, running).map(|review| {
            if reviews::is_spent(review, running) {
                return format!("{line}. Its review has no result.");
            }
            let (title, _) = pending_review(review, running, true);
            format!("{line}. {}", sentence(&title))
        });
        return review.unwrap_or(line);
    }
    let halts: Vec<_> = halts(experiment)
        .into_iter()
        .map(|(program, reason)| {
            // A narrow head cuts the reason: that it halted comes first.
            let halted = format!("{program} halted: ");
            sentence(&reason.replacen(&format!("{program}: "), &halted, 1))
        })
        .chain(lost(experiment, running))
        .collect();
    let halts = halts.join(" ");
    if running {
        let waits = experiment.runs.iter().any(|r| waits_for_place(&r.outcome));
        let line = if counts.building == 0 && waits {
            format!("{line}, waits for a free place")
        } else {
            format!("{line}, {} building", counts.building)
        };
        return if halts.is_empty() {
            line
        } else {
            format!("{line}. {halts}")
        };
    }
    if !halts.is_empty() {
        return format!("{line}. {halts}");
    }
    let waits = experiment
        .runs
        .iter()
        .map(|r| &r.outcome)
        .filter(|o| o.state == State::Waiting && !waits_its_turn(o) && !o.lost);
    match waits.map(|o| o.reason.as_str()).find(|r| !r.is_empty()) {
        Some(reason) => format!("{line}. {}", sentence(reason)),
        None => line,
    }
}

/// That builds were cut off and cannot go on, so that the user says what becomes of them. `None` while others are
/// built: then nothing can be done yet.
fn lost(experiment: &Experiment, running: bool) -> Option<String> {
    match reviews::lost(experiment) {
        _ if running => None,
        0 => None,
        1 => Some("1 build was cut off.".into()),
        n => Some(format!("{n} builds were cut off.")),
    }
}

/// On a row of the list, what does not go on by itself: "Codex halted, 1 build cut off".
pub fn held(experiment: &Experiment) -> String {
    let halted = match experiment.hides_names() {
        // Which program it was could tell whose results are there already.
        true => String::new(),
        false => halted(experiment),
    };
    let lost = match reviews::lost(experiment) {
        0 => String::new(),
        n => format!("{} cut off", builds(n as u32)),
    };
    let parts = [halted, lost];
    let parts: Vec<_> = parts.into_iter().filter(|p| !p.is_empty()).collect();
    parts.join(", ")
}

/// Before a build that was cut off is built again: what that takes.
pub fn build_again(experiment: &Experiment, run: &Run) -> String {
    let version = experiment.versions.iter().find(|v| v.id == run.version);
    let provider = version.and_then(|v| Provider::of(&v.model));
    let mut others = experiment.versions.iter().map(|v| Provider::of(&v.model));
    let (which, takes) = match version {
        Some(version) if !experiment.hides_names() => (
            format!("{} of {}", self::run(run.number), version.title),
            format!(
                "one more session of {} on your {}",
                model(&version.model),
                account(provider)
            ),
        ),
        _ if others.all(|other| other == provider) => (
            "A build".into(),
            format!("one more session on your {}", account(provider)),
        ),
        // The account would tell which version it is of.
        _ => (
            "A build".into(),
            format!(
                "one more session on your {} or your {}",
                Provider::Claude.account(),
                Provider::OpenAi.account()
            ),
        ),
    };
    let is_lost = reviews::is_lost(&run.outcome);
    // Without this one, which Continue would go on with if it were not lost.
    let done = reviews::ended(Counts::of(experiment)) + reviews::lost(experiment);
    let rest = if done + usize::from(!is_lost) < experiment.runs.len() {
        " The other builds that are left go on too."
    } else {
        ""
    };
    if !is_lost {
        return format!(
            "{which} was cut off, and Continue may still go on where it was. Built again, it loses what it has, starts from the beginning and takes {takes}.{rest}"
        );
    }
    format!(
        "{which} was cut off and cannot go on where it was. It starts from the beginning and takes {takes}.{rest}"
    )
}

/// Before a build that was cut off is left out: what that means for the comparison.
pub fn leave_out(experiment: &Experiment, run: &Run) -> String {
    let mut versions = experiment.versions.iter();
    let version = versions.find(|v| v.id == run.version);
    let (which, then) = match version.filter(|_| !experiment.hides_names()) {
        Some(version) => {
            let title = &version.title;
            let runs = experiment.runs.iter().filter(|r| r.version == run.version);
            let now = runs.count() - reviews::left_out(experiment, &run.version);
            let then = match now - 1 {
                0 => format!("No build of {title} is left then, so it is not compared at all."),
                left => format!(
                    "{title} is then compared with {} instead of {now}.",
                    builds(left as u32)
                ),
            };
            (format!("{} of {title}", self::run(run.number)), then)
        }
        None => (
            "A build".into(),
            "Its version is then compared with fewer builds, or not at all if this was its last one."
                .into(),
        ),
    };
    let was_cut = if reviews::is_lost(&run.outcome) {
        "was cut off and cannot go on where it was. Left out, it does not count"
    } else {
        "was cut off, and Continue may still go on where it was. Left out, it loses what it has and does not count"
    };
    format!(
        "{which} {was_cut}: not as failed, and not in times, costs or places. {then} You cannot undo this."
    )
}

/// "A", "A and B", "A, B and C"
pub fn list<'a>(names: impl Iterator<Item = &'a str>) -> String {
    let names: Vec<_> = names.collect();
    match names.as_slice() {
        [] => String::new(),
        [one] => (*one).into(),
        [first @ .., last] => format!("{} and {last}", first.join(", ")),
    }
}

/// What becomes of the benchmarks at work when the app ends. `owners`: who started each, "" for the user.
pub fn quit(owners: &[String]) -> String {
    let mut others: Vec<_> = owners.iter().filter(|o| !o.is_empty()).collect();
    let of_others = others.len();
    others.sort();
    others.dedup();
    let names = list(others.iter().map(|o| o.as_str()));
    let (goes_on, cut) = if owners.len() == 1 {
        ("It goes on", "When you stop it, its")
    } else {
        ("They go on", "When you stop them, their")
    };
    let whose = match (of_others, owners.len()) {
        (0, _) => String::new(),
        (1, 1) => format!(" It was started by {names}."),
        (n, all) if n == all => format!(" They were started by {names}."),
        (1, all) => format!(" 1 of the {all} was started by {names}."),
        (n, all) => format!(" {n} of the {all} were started by {names}."),
    };
    format!(
        "{goes_on} in the background without this app.{whose} {cut} builds at work are cut off, and go on where they were when you continue."
    )
}

// ---- The user's own ranking ----

/// "1st"
pub fn place(number: usize) -> String {
    let end = match (number % 10, number % 100) {
        (_, 11..=13) => "th",
        (1, _) => "st",
        (2, _) => "nd",
        (3, _) => "rd",
        _ => "th",
    };
    format!("{number}{end}")
}

/// What the choice of a new benchmark means.
pub fn when_to_rank(first: bool) -> &'static str {
    if first {
        "It waits for you: you can watch the builds, but which version made which result stays hidden until you have ranked them."
    } else {
        "It finishes without you. Rank the results and write notes whenever you like."
    }
}

/// What it means to finish.
pub const FINISH: &str = "Your grades are fixed after this, and you see which version made each result. You can still write and change your notes.";

/// How far the grading is: "5 of 18 graded".
pub fn graded(done: usize, of: usize) -> String {
    if done == of {
        format!("All {of} graded")
    } else {
        format!("{done} of {of} graded")
    }
}

/// Why it can't be finished yet.
pub fn ungraded(left: usize) -> String {
    match left {
        1 => "1 result has no grade yet".into(),
        n => format!("{n} results have no grade yet"),
    }
}

/// What a finished ranking is worth.
pub fn own_kind(is_blind: bool) -> &'static str {
    if is_blind {
        "Ranked blind"
    } else {
        "Ranked, not blind"
    }
}

/// Beside the mean grade of a version; "" when none of its builds failed.
pub fn failed_as_nothing(failed: usize) -> String {
    match failed {
        0 => String::new(),
        1 => "1 failed build counts as 0".into(),
        n => format!("{n} failed builds count as 0"),
    }
}

/// Two windows graded the same result: what the other one did, and the words to keep this one or to take that.
pub fn two_grades(mine: Option<u8>, theirs: Option<u8>) -> [String; 3] {
    [
        theirs.map_or("Another window took it back".into(), |g| {
            format!("Another window gave it {g}")
        }),
        mine.map_or("Leave it empty".into(), |g| format!("Keep {g}")),
        theirs.map_or("Take it back".into(), |g| format!("Take {g}")),
    ]
}

/// Grades and notes that wait for a choice.
pub fn disputed(count: usize) -> String {
    match count {
        1 => "Another window changed what you wrote".into(),
        n => format!("Another window changed {n} things you wrote"),
    }
}

/// "7.5", and "7" for a whole one.
pub fn mean_grade(mean: f64) -> String {
    let text = format!("{mean:.1}");
    text.strip_suffix(".0").map_or(text.clone(), str::to_owned)
}

/// Of a version in the user's ranking: "7.5 of 10", or its place in one from before there were grades.
pub fn own_standing(rank: &HumanRank) -> String {
    rank.mean_grade.map_or_else(
        || place(rank.place as usize),
        |mean| format!("{} of 10", mean_grade(mean)),
    )
}

/// Why there is nothing to rank, a title and a text.
pub fn nothing_to_rank(counts: Counts) -> (&'static str, String) {
    if counts.is_finished() {
        (
            "There is nothing to rank",
            "No build of this benchmark has a result.".into(),
        )
    } else {
        (
            "You can rank once every build has ended",
            progress(counts) + ".",
        )
    }
}

/// In place of everything that could tell who made a result while nothing runs, a title and a text.
pub fn hidden(experiment: &Experiment) -> (&'static str, &'static str) {
    let counts = Counts::of(experiment);
    if counts.is_finished() && counts.done > 0 {
        (
            "Ready for your ranking",
            "Every result has a letter. You see which version made it, its time and its cost once you have ranked.",
        )
    } else if counts.is_finished() {
        (
            "There is nothing to rank",
            "No build of this benchmark has a result.",
        )
    } else if !reviews::can_continue(experiment) && reviews::lost(experiment) > 1 {
        (
            "Some builds were cut off",
            "They cannot go on where they were. Build them again or leave them out, one after the other. Once every build has ended you rank the results here.",
        )
    } else if !reviews::can_continue(experiment) {
        (
            "A build was cut off",
            "It cannot go on where it was. Build it again or leave it out. Once every build has ended you rank the results here.",
        )
    } else {
        (
            "The benchmark is not finished",
            "Continue it. Once every build has ended you rank the results here, without knowing which version made which.",
        )
    }
}

/// Under the title of a benchmark whose results are hidden: nothing here names a version.
fn hidden_line(experiment: &Experiment, running: bool) -> String {
    let counts = Counts::of(experiment);
    let (case, by) = (other_case(experiment).unwrap_or_default(), by(experiment));
    let parts = [case, &by, &progress(counts)];
    let parts: Vec<_> = parts.into_iter().filter(|p| !p.is_empty()).collect();
    let line = capital(&parts.join(", "));
    // Which program it was could tell whose results are there already.
    let halted = !halts(experiment).is_empty();
    let pending = reviews::pending(experiment, running);
    let review = match (pending, reviews::newest(experiment)) {
        (Some(_), _) if running && counts.is_finished() => "An AI review is under way.",
        (None, Some(_)) => "The AI review is done, shown after your ranking.",
        _ if counts.building > 0 && halted => {
            return format!("{line}, {} building. Some builds halted.", counts.building);
        }
        _ if counts.building > 0 => return format!("{line}, {} building", counts.building),
        _ if halted => "Some builds halted. Continue goes on with them.",
        _ => match &lost(experiment, running) {
            Some(lost) => return format!("{line}. {lost}"),
            None => return line,
        },
    };
    format!("{line}. {review}")
}

/// The best one by the user's own ranking: "You prefer Opus". Several can share the first place.
pub fn own_verdict<'a>(ranks: &[HumanRank], title: impl Fn(&str) -> &'a str) -> String {
    let best = ranks.iter().filter(|r| r.place == 1);
    let best: Vec<_> = best.map(|r| title(&r.version)).collect();
    match best.as_slice() {
        [] => String::new(),
        [one] => format!("You prefer {one}"),
        more => format!("You like {} the same", list(more.iter().copied())),
    }
}

/// Of the best: "Ranked blind. Its mean grade is 7.5 of 10." From before there were grades: "It won 83 % of its
/// comparisons."
pub fn own_result(is_blind: bool, ranks: &[HumanRank]) -> String {
    let kind = own_kind(is_blind);
    let Some(first) = ranks.first() else {
        return format!("{kind}.");
    };
    let is_alone = ranks.iter().filter(|r| r.place == 1).count() == 1;
    match first.mean_grade {
        Some(mean) => {
            let of = if is_alone { "Its" } else { "Their" };
            format!("{kind}. {of} mean grade is {} of 10.", mean_grade(mean))
        }
        None => {
            let won = if is_alone { "It" } else { "Each" };
            format!(
                "{kind}. {won} won {} % of its comparisons.",
                whole(first.wins)
            )
        }
    }
}

/// Of a run in the user's order: "You put it 2nd of 6."
pub fn own_place(place: usize, of: usize) -> String {
    format!("You put it {} of {of}.", self::place(place))
}

/// Of a run: "You gave it 8 of 10."
pub fn own_grade(grade: u8) -> String {
    format!("You gave it {grade} of 10.")
}

/// Whether the user and the review name the same best version. `best` are the titles the review leads with.
pub fn agreement(is_same: bool, best: &[&str], reviewer: &str) -> String {
    let best_ones = list(best.iter().copied());
    match (is_same, best.len()) {
        (true, _) => format!("{reviewer} agrees with you about the best."),
        (false, 1) => format!("{reviewer} disagrees: it puts {best_ones} first."),
        _ => format!("{reviewer} finds {best_ones} too close to call."),
    }
}

// ---- What the agents do now ----

/// Under the agents of a blind one.
pub const RANK_LATER: &str = "Once every build is finished you rank the results here. Which version each agent belongs to stays hidden until you have ranked them.";
/// On a model that its build is still at work on.
pub const SO_FAR: &str = "So far";
/// Where a render of an agent will be.
pub const NO_RENDER: &str = "No render yet";

/// Its number is that of its place on the page: it stands for no run and no version.
pub fn agent(place: usize) -> String {
    format!("Agent {place}")
}

/// Shorter ones are common and say nothing.
const LONG_SILENCE: u64 = 120;

pub fn step(step: Step) -> &'static str {
    match step {
        Step::Starting => "Starting",
        Step::Thinking => "Thinking",
        Step::Reading => "Reading",
        Step::Writing => "Writing a file",
        Step::Blender => "Running Blender",
        Step::Command => "Running a command",
        Step::Looking => "Looking at a picture",
    }
}

/// On the page of a blind one: how often a model reads, writes or runs commands could tell which one it is.
pub fn blind_step(step: Step) -> &'static str {
    match step {
        Step::Reading | Step::Writing | Step::Command => "Working on files",
        Step::Starting | Step::Thinking | Step::Blender | Step::Looking => self::step(step),
    }
}

/// "No sign for 4 min"; "" while it is short.
pub fn silence(heard: Option<u64>, now: u64) -> String {
    let silent = heard.map_or(0, |heard| now.saturating_sub(heard));
    if silent < LONG_SILENCE {
        return String::new();
    }
    format!("No sign for {}", minutes((silent / 60) as u32))
}

/// "7 of 18 builds finished", with or without their pictures, as the bar counts them.
pub fn finished(counts: Counts) -> String {
    format!(
        "{} of {} builds finished",
        reviews::ended(counts) + counts.built,
        counts.all
    )
}

/// Of the builds of a blind one, beside how many are finished: "2 building, 9 waiting, 1 failed".
pub fn left(experiment: &Experiment) -> String {
    let count = |is: fn(&Outcome) -> bool| {
        let outcomes = experiment.runs.iter().map(|r| &r.outcome);
        outcomes.filter(|o| is(o)).count()
    };
    let parts = [
        (count(|o| o.state == State::Building), "building"),
        (count(|o| o.state == State::Waiting && !o.lost), "waiting"),
        (count(reviews::is_lost), "cut off"),
        (count(|o| o.state == State::Failed), "failed"),
        (count(|o| o.state == State::LeftOut), "left out"),
    ];
    let parts = parts.iter().filter(|(count, _)| *count > 0);
    let parts: Vec<_> = parts.map(|(count, how)| format!("{count} {how}")).collect();
    parts.join(", ")
}

/// What goes on while the page of a blind one that runs shows no agent, a title and a text: no build is at work, or
/// nothing is told of one.
pub fn pause(experiment: &Experiment) -> (String, String) {
    let is = |state| experiment.runs.iter().any(|r| r.outcome.state == state);
    if experiment.hides_order() && is(State::Building) {
        return (
            "The builds are at work".into(),
            "A blind benchmark made with an older Blender Bench has no live pictures. You rank the results once all builds are finished.".into(),
        );
    }
    if Counts::of(experiment).is_finished() {
        let review = reviews::pending(experiment, true);
        return match review.filter(|r| !reviews::is_spent(r, true)) {
            Some(review) if review.state == ReviewState::Reviewing => (
                "An AI review is under way".into(),
                format!(
                    "{}. You need not wait for it: it shows after your own ranking.",
                    pass(review)
                ),
            ),
            Some(_) => (
                "An AI review comes next".into(),
                "It starts by itself. You need not wait for it: it shows after your own ranking."
                    .into(),
            ),
            None => (
                "Every build has ended".into(),
                "The benchmark finishes by itself in a moment.".into(),
            ),
        };
    }
    let (title, text) = if is(State::Photographing) || is(State::Built) {
        (
            "Taking the pictures",
            "Every result is photographed from the same angles. This takes a few minutes.",
        )
    } else if experiment.runs.iter().any(|r| waits_for_place(&r.outcome)) {
        (
            "Waiting for a free place",
            "Other work on this PC comes first. The builds start by themselves.",
        )
    } else {
        ("The next build starts soon", "It starts by itself.")
    };
    (title.into(), text.into())
}

// ---- Models and their accounts ----

/// Over its models in a picker.
pub fn maker(provider: Provider) -> &'static str {
    match provider {
        Provider::Claude => "Claude",
        Provider::OpenAi => "OpenAI",
    }
}

/// "Claude allowance"
fn account(provider: Option<Provider>) -> &'static str {
    provider.map_or("account", Provider::account)
}

/// "Builds on your ChatGPT plan."
pub fn builds_on(provider: Option<Provider>) -> String {
    format!("Builds on your {}.", account(provider))
}

/// Whose account pays for a new benchmark, by the number of builds of each.
pub fn spends(claude: u32, openai: u32) -> String {
    let alone = |provider: Provider| {
        format!(
            "They use your {} and run without asking for your approval.",
            provider.account()
        )
    };
    match (claude, openai) {
        (0, 0) => "Builds run without asking for your approval.".into(),
        (_, 0) => alone(Provider::Claude),
        (0, _) => alone(Provider::OpenAi),
        _ => format!(
            "{} on your {}, {openai} on your {}. They run without asking for your approval.",
            builds(claude),
            Provider::Claude.account(),
            Provider::OpenAi.account()
        ),
    }
}

// ---- Reviews ----

pub const NO_REVIEW: &str = "No review";
/// The reason of a review that was stopped.
const STOPPED: &str = "Stopped";

/// "Fable 5.2, high effort"
pub fn reviewer(reviewer: &Reviewer) -> String {
    format!(
        "{}, {} effort",
        model(&reviewer.model),
        effort(&reviewer.effort)
    )
}

/// What a review takes and what it sees. `id`: of the model. `later`: it is for a benchmark that is not built yet.
pub fn review_costs(id: &str, off: bool, later: bool) -> String {
    if off {
        return "The results are not scored. You can ask for a review when the benchmark is finished."
            .into();
    }
    let when = if later { ", after the pictures" } else { "" };
    format!(
        "{PASSES} sessions of {} (up to {MOST_SESSIONS} if answers are unusable) on your {}{when}. It sees neither which version made a result nor its time.",
        model(id),
        account(Provider::of(id))
    )
}

pub fn may_favour(model: &str) -> String {
    format!("{model} is also compared here and may favour its own work.")
}

/// A score, always rounded the same way, so that what is shown adds up.
pub fn whole(score: f64) -> String {
    format!("{:.0}", score.round())
}

fn points(count: f64) -> String {
    let count = count.round().max(1.0) as u32;
    self::count(count, "point", "points")
}

/// Which version is best, and by how much. `title` gives the name of a version.
pub fn verdict<'a>(ranks: &[Rank], title: impl Fn(&str) -> &'a str) -> (String, String) {
    let leaders = reviews::leaders(ranks);
    let name = |rank: &Rank| title(&rank.version);
    // As they are shown, so that the numbers add up.
    let apart = |a: &Rank, b: &Rank| points(a.score.round() - b.score.round());
    match ranks {
        [] => Default::default(),
        [only] => (
            format!("{} scores {} of 100", name(only), whole(only.score)),
            "There is no other version to compare it with.".into(),
        ),
        [best, next, ..] if leaders == 1 => (
            format!("{} is best", name(best)),
            format!(
                "It scores {} of 100, {} more than {}.",
                whole(best.score),
                apart(best, next),
                name(next)
            ),
        ),
        [best, ..] => (
            "Too close to call".into(),
            format!(
                "{} are within {}. More builds could tell them apart.",
                list(ranks[..leaders].iter().map(name)),
                apart(best, &ranks[leaders - 1])
            ),
        ),
    }
}

/// "75 % quality, 25 % speed"
pub fn share(quality: f32) -> String {
    let quality = (quality * 100.0).round();
    format!("{quality:.0} % quality, {:.0} % speed", 100.0 - quality)
}

/// Inside a sentence: "just now".
pub fn small(text: &str) -> String {
    let mut letters = text.chars();
    let first = letters.next();
    first.map_or(String::new(), |c| c.to_lowercase().chain(letters).collect())
}

/// "3 done, 1 failed"
pub fn ended(done: usize, failed: usize, left_out: usize) -> String {
    if done + failed + left_out == 0 {
        return "No build has ended yet".into();
    }
    let done = (done + failed > 0).then(|| format!("{done} done"));
    let parts: Vec<_> = done.into_iter().chain(not_done(failed, left_out)).collect();
    parts.join(", ")
}

/// Beside the quality of a version, a line for each: "1 failed".
pub fn missing(failed: usize, left_out: usize) -> String {
    not_done(failed, left_out).collect::<Vec<_>>().join("\n")
}

/// In place of the ranking, a title and a text.
pub fn no_review(counts: Counts) -> (&'static str, &'static str) {
    if counts.is_finished() && counts.done == 0 {
        (
            "There is nothing to review",
            "No build of this benchmark has a result.",
        )
    } else if counts.is_finished() {
        (
            "Which version is best?",
            "A model scores every result without knowing which version made it. Then the versions are ranked here by quality and time.",
        )
    } else {
        (
            "The ranking comes after the builds",
            "Once every build has ended and has its pictures, you can ask for a review here.",
        )
    }
}

/// "Pass 2 of 3"
pub fn pass(review: &Review) -> String {
    format!("Pass {} of {PASSES}", (review.passes + 1).min(PASSES))
}

/// It does not go on by itself.
pub fn is_review_halted(review: &Review, running: bool) -> bool {
    let waits = review.reason.is_empty() || review.reason.trim_end_matches('.') == FREE_PLACE;
    !running || (review.state == ReviewState::Waiting && !waits)
}

/// How a review that is not finished goes, a title and a text.
pub fn pending_review(review: &Review, running: bool, is_built: bool) -> (String, String) {
    let model = model(&review.reviewer.model);
    if !is_built {
        return (
            format!("{model} reviews the results next"),
            "It starts by itself once every build has ended and has its pictures.".into(),
        );
    }
    if reviews::is_spent(review, running) {
        return (
            format!("The review by {model} has no result"),
            format!(
                "None of the {MOST_SESSIONS} sessions a review may take is left, and it has too few usable answers. Only a new review can give a result."
            ),
        );
    }
    if is_review_halted(review, running) {
        let left = match review.passes {
            0 => "Continue starts it again.".into(),
            1 => format!("1 of {PASSES} passes is kept, and Continue goes on from there."),
            n => format!("{n} of {PASSES} passes are kept, and Continue goes on from there."),
        };
        if reviews::is_new(review) {
            return (
                format!("The review by {model} has not started"),
                if review.reason == reviews::ASKED {
                    // It goes away when it is refused: Continue is not for it.
                    "It was asked for just now. If it does not start by itself, ask for it again."
                } else {
                    "Every build has ended. Continue starts it."
                }
                .into(),
            );
        }
        let reason = review.reason.trim_end_matches('.');
        // A review at work that nobody works on: its process is gone.
        return if reason.is_empty() || reason == STOPPED || reason == FREE_PLACE {
            (format!("The review by {model} was stopped"), left)
        } else {
            (
                format!("The review by {model} halted"),
                format!("{} {left}", sentence(reason)),
            )
        };
    }
    if review.state == ReviewState::Reviewing {
        return (
            format!("{model} is reviewing"),
            "Each pass is a new session that looks at every result.".into(),
        );
    }
    (
        format!("{model} waits for a free place"),
        "Other work on this PC comes first. It starts by itself.".into(),
    )
}

/// "Quality 86"
pub fn quality(quality: f64) -> String {
    format!("Quality {}", whole(quality))
}

/// How far the passes of a review are apart on one run.
pub fn spread(spread: f64) -> String {
    if spread < 0.5 {
        format!("All {PASSES} passes agree")
    } else {
        format!("The {PASSES} passes are {} apart", points(spread))
    }
}

pub fn run(number: u32) -> String {
    format!("Run {number}")
}

fn capital(text: &str) -> String {
    let mut letters = text.chars();
    let first = letters.next();
    first.map_or(String::new(), |c| c.to_uppercase().chain(letters).collect())
}

/// Starts large and ends with a full stop.
fn sentence(text: &str) -> String {
    let text = text.trim();
    let large = capital(text);
    if text.is_empty() || text.ends_with(['.', '!', '?']) {
        large
    } else {
        format!("{large}.")
    }
}

/// The state, and why.
pub fn outcome(outcome: &Outcome) -> String {
    if waits_for_place(outcome) {
        return FREE_PLACE.into();
    }
    if outcome.state == State::LeftOut {
        // Its reason is still that of the cut, with what could be done then.
        return state(outcome.state).into();
    }
    let mut state = state(outcome.state).to_owned();
    if outcome.state != State::Waiting && outcome.resumed > 0 {
        state = format!("{state}, resumed{}", times(outcome.resumed));
    }
    if outcome.reason.is_empty() {
        state
    } else {
        format!("{state}. {}", sentence(&outcome.reason))
    }
}

/// After a verb: "", " twice", " 3 times"
fn times(count: u32) -> String {
    match count {
        0 | 1 => String::new(),
        2 => " twice".into(),
        n => format!(" {n} times"),
    }
}

/// Of a finished run: "14 min 32 s, 3,264 triangles"
pub fn result(outcome: &Outcome) -> String {
    let time = duration(outcome.seconds);
    let triangles = outcome.checks.as_ref().map(|c| number(c.triangles.into()));
    triangles.map_or(time.clone(), |triangles| {
        format!("{time}, {triangles} triangles")
    })
}

fn count(number: u32, one: &str, more: &str) -> String {
    format!("{number} {}", if number == 1 { one } else { more })
}

/// All there is to know about a run, a line for each kind.
pub fn details(experiment: &Experiment, run: &Run, running: bool) -> String {
    let of = &run.outcome;
    if of.state == State::LeftOut {
        return "Left out. It was cut off and not built again. It does not count: not as failed, and not in times, costs or places.".into();
    }
    let mut lines = vec![if reviews::is_lost(of) && !of.reason.is_empty() {
        sentence(&of.reason)
    } else {
        sentence(&run_line(experiment, run, running))
    }];
    let has_ended = reviews::counts(of);
    if of.resumed > 0 && !of.lost {
        let what = match has_ended {
            false => "",
            true if of.cost_usd > 0.0 => " Its time and cost are of all parts.",
            true => " Its time is of all parts.",
        };
        lines.push(format!(
            "It was cut off{} and went on where it was.{what}",
            times(of.resumed)
        ));
    }
    if has_ended {
        let took = duration(of.seconds);
        // 0 is unknown, of both.
        lines.push(if of.model_seconds > 0.0 {
            let worked = duration(of.model_seconds);
            format!("It took {took}, of which the model worked {worked}.")
        } else {
            format!("It took {took}.")
        });
        let turns = count(of.turns, "turn", "turns");
        lines.push(if of.cost_usd > 0.0 {
            format!("{turns} for {} at list price.", money(of.cost_usd))
        } else if of.resumed > 0 && of.turns == 0 {
            "Its cost and turns are unknown: a part that was cut off did not report them.".into()
        } else {
            format!("{turns}. The cost is unknown.")
        });
        if let Some(cached) = of.cached {
            lines.push(format!(
                "{:.0}% of what it read came from the cache, which costs less.",
                cached * 100.0
            ));
        }
    }
    if let Some(checks) = &of.checks {
        lines.push(format!(
            "{} triangles, {}, {}, {}.",
            number(checks.triangles.into()),
            count(checks.objects, "object", "objects"),
            count(checks.materials, "material", "materials"),
            count(checks.textures, "texture", "textures"),
        ));
        let [width, depth, height] = checks.size;
        lines.push(format!(
            "{width:.2} m wide, {depth:.2} m deep and {height:.2} m high."
        ));
        if checks.non_manifold_edges > 0 {
            lines.push(format!(
                "{} open or shared by more than two faces.",
                count(checks.non_manifold_edges, "edge is", "edges are")
            ));
        }
    }
    lines.join("\n")
}

pub fn model(id: &str) -> &str {
    let known = MODELS.iter().find(|m| m.id == id);
    known.map_or(id, |m| m.title)
}

fn effort(id: &str) -> String {
    let known = EFFORTS.iter().find(|(_, known)| *known == id);
    known.map_or(id, |(name, _)| name).to_lowercase()
}

pub fn short_hash(hash: &str) -> &str {
    hash.get(..7).unwrap_or(hash)
}

/// "Opus 5.6, high effort, skills 9f3c2e1"
pub fn version(version: &Version) -> String {
    version_with(version, "latest skills")
}

/// Of a version that a benchmark copied: the latest skills may be others by now.
pub fn version_then(version: &Version) -> String {
    version_with(version, "skills as they were")
}

fn version_with(version: &Version, working_copy: &str) -> String {
    let skills = match &version.skills {
        Skills::None => "no skills".into(),
        Skills::WorkingCopy => working_copy.into(),
        Skills::Commit(hash) => format!("skills {}", short_hash(hash)),
    };
    format!(
        "{}, {} effort, {skills}",
        model(&version.model),
        effort(&version.effort)
    )
}

/// The name of an angle: `front-left` is "Front left".
pub fn angle(view: &View) -> String {
    capital(&view.name.replace(['-', '_'], " "))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn running(title: &str, by: &str) -> Experiment {
        let case = bench::Case {
            id: "crate".into(),
            title: "Wooden crate".into(),
            minutes: 30,
            views: Vec::new(),
        };
        let run = bench::Run {
            id: "a-1".into(),
            version: "a".into(),
            number: 1,
            dir: "".into(),
            outcome: Outcome {
                reason: FREE_PLACE.into(),
                ..Outcome::default()
            },
        };
        Experiment {
            id: "e".into(),
            title: title.into(),
            created: 0,
            by: by.into(),
            parallel: 1,
            case,
            versions: Vec::new(),
            runs: vec![run],
            case_dir: "".into(),
            reviews: Vec::new(),
            human_first: false,
            mixed: false,
            judgement: None,
        }
    }

    #[test]
    fn the_line_of_a_benchmark_says_each_thing_once() {
        assert_eq!(
            benchmark_line(&running("Do the skills help?", ""), true),
            "0 of 1 done, waits for a free place. Wooden crate"
        );
        let same = running("Wooden crate", "blender-agent");
        assert_eq!(
            benchmark_line(&same, true),
            "0 of 1 done, waits for a free place. By blender-agent"
        );
        // A stopped one waits for nothing.
        assert_eq!(
            benchmark_line(&same, false),
            "0 of 1 done. By blender-agent"
        );
        assert_eq!(outcome(&same.runs[0].outcome), "Waits for a free place");
        let mut behind = running("Wooden crate", "");
        behind.runs[0].outcome.reason = SAME_VERSION.into();
        assert_eq!(benchmark_line(&behind, false), "0 of 1 done");
    }

    #[test]
    fn a_benchmark_counts_what_is_built_before_it_has_its_pictures() {
        let mut one = running("Wooden crate", "");
        one.runs[0].outcome = Outcome::default();
        one.runs = vec![one.runs[0].clone(); 3];
        assert!(!reviews::is_begun(&one));
        assert_eq!(progress(Counts::of(&one)), "0 of 3 done");
        // Cut off: it waits again.
        one.runs[0].outcome.started = Some(1);
        assert!(reviews::is_begun(&one));
        assert_eq!(progress(Counts::of(&one)), "0 of 3 done");
        one.runs[1].outcome.state = State::Built;
        assert_eq!(progress(Counts::of(&one)), "1 of 3 built");
        assert_eq!(Counts::of(&one).share(), 1.0 / 3.0);
    }

    #[test]
    fn leaving_a_build_out_says_what_it_does_and_names_nothing_that_is_blind() {
        let mut one = running("Wooden crate", "");
        one.versions.push(Version {
            id: "a".into(),
            title: "Opus".into(),
            model: "claude-opus-5-6".into(),
            effort: "high".into(),
            skills: Skills::None,
        });
        let mut second = one.runs[0].clone();
        second.number = 2;
        one.runs.push(second);
        let text = leave_out(&one, &one.runs[0]);
        assert!(text.starts_with("Run 1 of Opus was cut off"), "{text}");
        assert!(text.contains("with 1 build instead of 2"), "{text}");
        assert!(text.ends_with("You cannot undo this."), "{text}");
        one.runs[1].outcome.state = State::LeftOut;
        let text = leave_out(&one, &one.runs[0]);
        assert!(text.contains("No build of Opus is left"), "{text}");
        assert_eq!(progress(Counts::of(&one)), "0 of 2 done, 1 left out");
        one.human_first = true;
        let text = leave_out(&one, &one.runs[0]);
        assert!(!text.contains("Opus") && !text.contains("Run"), "{text}");
        assert!(text.contains("cannot undo"), "{text}");
    }

    #[test]
    fn giving_up_a_build_that_could_go_on_says_so_and_names_nothing_that_is_blind() {
        let mut one = running("Wooden crate", "");
        one.versions.push(Version {
            id: "a".into(),
            title: "Opus".into(),
            model: "claude-opus-5-6".into(),
            effort: "high".into(),
            skills: Skills::None,
        });
        let texts =
            |one: &Experiment| [build_again(one, &one.runs[0]), leave_out(one, &one.runs[0])];
        for text in texts(&one) {
            assert!(
                text.starts_with("Run 1 of Opus was cut off, and Continue may"),
                "{text}"
            );
            assert!(!text.contains("cannot go on"), "{text}");
            // It is the only one that is left.
            assert!(!text.contains("other builds"), "{text}");
        }
        one.runs.push(one.runs[0].clone());
        assert!(texts(&one)[0].contains("other builds that are left go on too"));
        one.human_first = true;
        for text in texts(&one) {
            assert!(!text.contains("Opus") && !text.contains("Run"), "{text}");
        }
    }

    #[test]
    fn a_damaged_file_does_not_tell_of_which_build_it_is() {
        let of = |file: &str| {
            damage(&Damaged {
                id: "e".into(),
                folder: "x/e".into(),
                error: format!("x/e{file}: EOF"),
            })
        };
        assert_eq!(
            of("\\runs\\opus-1\\outcome.json"),
            "outcome.json of a build cannot be read: EOF."
        );
        assert_eq!(
            of("/versions/opus/version.json"),
            "version.json of a version cannot be read: EOF."
        );
        assert_eq!(of("/judgement.json"), "judgement.json cannot be read: EOF.");
        let unusable = damage(&Damaged {
            id: "e".into(),
            folder: "x/e".into(),
            error: "\"opus\" is not a run id".into(),
        });
        assert!(!unusable.contains("opus"), "{unusable}");
    }

    #[test]
    fn numbers_and_times_read_well() {
        assert_eq!(duration(45.4), "45 s");
        assert_eq!(duration(760.0), "12 min 40 s");
        assert_eq!(duration(3900.0), "1 h 05 min");
        assert_eq!(minutes(240), "4 h");
        assert_eq!(minutes(150), "2 h 30 min");
        assert_eq!(number(8412.4), "8,412");
        assert_eq!(number(412.0), "412");
        assert_eq!(number(1_234_567.0), "1,234,567");
    }
}
