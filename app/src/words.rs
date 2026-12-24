//! What people read: times, money, names and states in words.

use bench::{Experiment, Outcome, Skills, State, Version, View};

use crate::figures::Counts;

/// Name and id, as the picker of a version offers them.
pub const MODELS: [(&str, &str); 4] = [
    ("Opus 5.6", "claude-opus-5-6"),
    ("Sonnet 5.6", "claude-sonnet-5-6"),
    ("Haiku 5.5", "claude-haiku-5-5"),
    ("Fable 5.2", "claude-fable-5-2"),
];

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

/// Under the title of an open benchmark: how far it is, and why it does not go on.
pub fn benchmark_line(experiment: &Experiment, running: bool) -> String {
    let counts = Counts::of(experiment);
    let line = format!("{}, {}", experiment.case.title, progress(counts));
    if running {
        return format!("{line}, {} building", counts.building);
    }
    let waits = experiment
        .runs
        .iter()
        .map(|r| &r.outcome)
        .filter(|o| o.state == State::Waiting);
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

pub fn run(number: u32) -> String {
    format!("Run {number}")
}

/// Starts large and ends with a full stop.
fn sentence(text: &str) -> String {
    let text = text.trim();
    let mut letters = text.chars();
    let large: String = letters
        .next()
        .map_or(String::new(), |c| c.to_uppercase().chain(letters).collect());
    if text.is_empty() || text.ends_with(['.', '!', '?']) {
        large
    } else {
        format!("{large}.")
    }
}

/// The state, and why.
pub fn outcome(outcome: &Outcome) -> String {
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
pub fn details(of: &Outcome) -> String {
    let mut lines = vec![sentence(&outcome(of))];
    if !matches!(of.state, State::Waiting | State::Building) {
        let turns = count(of.turns, "turn", "turns");
        lines.push(format!(
            "It took {}, of which the model worked {}.",
            duration(of.seconds),
            duration(of.model_seconds)
        ));
        lines.push(format!("{turns} for {} at list price.", money(of.cost_usd)));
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
    MODELS
        .iter()
        .find(|(_, known)| *known == id)
        .map_or(id, |(name, _)| name)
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
    let name = view.name.replace(['-', '_'], " ");
    let mut letters = name.chars();
    letters.next().map_or(String::new(), |first| {
        first.to_uppercase().chain(letters).collect()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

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
