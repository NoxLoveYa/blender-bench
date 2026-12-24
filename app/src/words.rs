//! What people read: times, money, names and states in words.

use bench::figures::{Counts, HumanRank, Rank};
use bench::{
    Experiment, MODELS, MOST_SESSIONS, Outcome, PASSES, Provider, Review, ReviewState, Reviewer,
    Run, Skills, State, Version, View,
};

use crate::reviews;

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
    outcomes.any(|o| !matches!(o.state, State::Waiting | State::Building) && o.cost_usd <= 0.0)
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

/// "9 of 15 done, 3 failed"
pub fn progress(counts: Counts) -> String {
    let done = format!("{} of {} done", counts.done, counts.all);
    if counts.failed > 0 {
        format!("{done}, {} failed", counts.failed)
    } else {
        done
    }
}

pub fn state(state: State) -> &'static str {
    match state {
        State::Waiting => "Waiting",
        State::Building => "Building",
        State::Built => "Built, its pictures come next",
        State::Photographing => "Taking its pictures",
        State::Done => "Done",
        State::Failed => "Failed",
    }
}

/// "3 benchmarks, 1 running"
pub fn benchmarks(all: usize, running: usize) -> String {
    match (all, running) {
        (0, _) => String::new(),
        (1, 0) => "1 benchmark".into(),
        (_, 0) => format!("{all} benchmarks"),
        (1, _) => "1 benchmark, running".into(),
        _ => format!("{all} benchmarks, {running} running"),
    }
}

/// The reason of a run that waits because the whole PC builds enough already.
const FREE_PLACE: &str = "Waits for a free place";

fn waits_for_place(outcome: &Outcome) -> bool {
    outcome.state == State::Waiting && outcome.reason.trim_end_matches('.') == FREE_PLACE
}

/// The programs that halted, each with its first reason: the builds of the other one go on.
fn halts(experiment: &Experiment) -> Vec<(&'static str, &str)> {
    let waiting = |o: &&Outcome| o.state == State::Waiting;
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
    if of.state == State::Waiting && (of.reason.is_empty() || waits_for_place(of)) {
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

/// Under the title of an open benchmark: whose it is, how far it is, and why it does not go on.
pub fn benchmark_line(experiment: &Experiment, running: bool) -> String {
    if experiment.hides_names() {
        return hidden_line(experiment, running);
    }
    let counts = Counts::of(experiment);
    let (case, by) = (other_case(experiment).unwrap_or_default(), by(experiment));
    let parts = [case, &by, &progress(counts)];
    let parts: Vec<_> = parts.into_iter().filter(|p| !p.is_empty()).collect();
    let line = capital(&parts.join(", "));
    if counts.is_finished() {
        // The builds are done: what is left is a review.
        let review = reviews::pending(experiment).map(|review| {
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
        // One that waited for a place has no trouble.
        .filter(|o| o.state == State::Waiting && !waits_for_place(o));
    match waits.map(|o| o.reason.as_str()).find(|r| !r.is_empty()) {
        Some(reason) => format!("{line}. {}", sentence(reason)),
        None => line,
    }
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
    let (goes_on, lost) = if owners.len() == 1 {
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
        "{goes_on} in the background without this app.{whose} {lost} builds at work are lost and start over later."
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
        "It waits for you: names, times and costs stay hidden until you have ranked the results."
    } else {
        "It finishes without you. Rank the results and write notes whenever you like."
    }
}

/// What a submit means. `left`: so many results have no place.
pub fn submit(left: usize) -> String {
    let left = match left {
        0 => "",
        1 => "The result without a place counts as last. ",
        _ => "The results without a place share the last one. ",
    };
    format!("{left}The order cannot change afterwards. You can still write and change your notes.")
}

/// What this ranking is worth.
pub fn own_kind(is_blind: bool, is_submitted: bool) -> &'static str {
    match (is_blind, is_submitted) {
        (true, false) => "Your blind ranking",
        (true, true) => "Your blind ranking, submitted",
        (false, false) => "Your ranking, counts as not blind",
        (false, true) => "Your ranking, submitted, not blind",
    }
}

pub fn disputed(notes: usize) -> String {
    match notes {
        1 => "Another window changed a note you wrote".into(),
        n => format!("Another window changed {n} notes you wrote"),
    }
}

/// "1st, won 83 %"
pub fn own_standing(place: u32, wins: f64) -> String {
    format!("{}, won {} %", self::place(place as usize), whole(wins))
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

/// In place of everything that could tell who made a result, a title and a text.
pub fn hidden(experiment: &Experiment, running: bool) -> (&'static str, &'static str) {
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
    } else if running {
        (
            "The results stay hidden until you rank them",
            "Once every build has ended you rank them here, without knowing which version made which.",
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
    let review = match (reviews::pending(experiment), reviews::newest(experiment)) {
        (Some(_), _) if running && counts.is_finished() => "An AI review is under way.",
        (None, Some(_)) => "The AI review is done, shown after your ranking.",
        _ if counts.building > 0 && halted => {
            return format!("{line}, {} building. Some builds halted.", counts.building);
        }
        _ if counts.building > 0 => return format!("{line}, {} building", counts.building),
        _ if halted => "Some builds halted. Continue goes on with them.",
        _ => return line,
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

/// Of the best: "Ranked blind. It won 83 % of its comparisons."
pub fn own_result(is_blind: bool, best: usize, wins: f64) -> String {
    let kind = if is_blind {
        "Ranked blind"
    } else {
        "Ranked, not blind"
    };
    let won = if best == 1 { "It" } else { "Each" };
    format!("{kind}. {won} won {} % of its comparisons.", whole(wins))
}

/// Of a run in the user's order: "You put it 2nd of 6."
pub fn own_place(place: usize, of: usize) -> String {
    format!("You put it {} of {of}.", self::place(place))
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
pub fn ended(done: usize, failed: usize) -> String {
    match (done, failed) {
        (0, 0) => "No build has ended yet".into(),
        (_, 0) => format!("{done} done"),
        _ => format!("{done} done, {failed} failed"),
    }
}

/// In place of the ranking, a title and a text.
pub fn no_review(is_built: bool) -> (&'static str, &'static str) {
    if is_built {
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
    if is_review_halted(review, running) {
        let left = match review.passes {
            0 => "Continue starts it again.".into(),
            1 => format!("1 of {PASSES} passes is kept, and Continue goes on from there."),
            n => format!("{n} of {PASSES} passes are kept, and Continue goes on from there."),
        };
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
    let state = state(outcome.state);
    if outcome.reason.is_empty() {
        state.into()
    } else {
        format!("{state}. {}", sentence(&outcome.reason))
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
    let mut lines = vec![sentence(&run_line(experiment, run, running))];
    if !matches!(of.state, State::Waiting | State::Building) {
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
        } else {
            format!("{turns}. The cost is unknown.")
        });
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
            judgement: None,
        }
    }

    #[test]
    fn the_line_of_a_benchmark_says_each_thing_once() {
        assert_eq!(
            benchmark_line(&running("Do the skills help?", ""), true),
            "Wooden crate, 0 of 1 done, waits for a free place"
        );
        let same = running("Wooden crate", "blender-agent");
        assert_eq!(
            benchmark_line(&same, true),
            "By blender-agent, 0 of 1 done, waits for a free place"
        );
        // A stopped one waits for nothing.
        assert_eq!(
            benchmark_line(&same, false),
            "By blender-agent, 0 of 1 done"
        );
        assert_eq!(outcome(&same.runs[0].outcome), "Waits for a free place");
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
