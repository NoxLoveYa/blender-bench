//! What a reviewer must answer, the check of it, and the scores from the passes.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::Score;
use crate::figures::round;

/// The four marks and their share of the quality.
const MARKS: [(&str, f64); 4] = [
    ("shape", 0.40),
    ("joins", 0.20),
    ("materials", 0.25),
    ("details", 0.15),
];

/// What one pass says about one run; `pass-<n>.json` is a list of them.
#[derive(Debug, PartialEq, Serialize, Deserialize)]
pub struct Mark {
    pub run: String,
    /// The letter of the run in this pass: the notes name results by it.
    pub label: String,
    /// As `MARKS`.
    pub marks: [f64; 4],
    pub note: String,
}

impl Mark {
    fn quality(&self) -> f64 {
        10.0 * MARKS
            .iter()
            .zip(self.marks)
            .map(|((_, share), mark)| share * mark)
            .sum::<f64>()
    }
}

/// The JSON schema of the answer for these letters.
pub fn schema(labels: &[(String, String)]) -> String {
    let letters: Vec<&str> = labels.iter().map(|(letter, _)| &**letter).collect();
    let mut properties = Map::new();
    properties.insert("label".into(), json!({ "type": "string", "enum": letters }));
    for (name, _) in MARKS {
        properties.insert(
            name.into(),
            json!({ "type": "number", "minimum": 0, "maximum": 10 }),
        );
    }
    properties.insert("note".into(), json!({ "type": "string" }));
    let required: Vec<String> = properties.keys().cloned().collect();
    json!({
        "type": "object",
        "additionalProperties": false,
        "required": ["results"],
        "properties": { "results": { "type": "array", "items": {
            "type": "object",
            "additionalProperties": false,
            "required": required,
            "properties": properties,
        } } },
    })
    .to_string()
}

/// The marks by run: every letter once, every mark from 0 to 10, a note each.
pub fn parse(answer: &Value, labels: &[(String, String)]) -> Result<Vec<Mark>, String> {
    let results = answer["results"]
        .as_array()
        .ok_or("there is no list of results")?;
    let mut found: Vec<Option<Mark>> = labels.iter().map(|_| None).collect();
    for result in results {
        let letter = result["label"].as_str().ok_or("a result has no letter")?;
        let at = labels
            .iter()
            .position(|(l, _)| l == letter)
            .ok_or_else(|| format!("there is no result {letter}"))?;
        let mut marks = [0.0; 4];
        for (mark, (name, _)) in marks.iter_mut().zip(MARKS) {
            *mark = result[name]
                .as_f64()
                .filter(|m| (0.0..=10.0).contains(m))
                .ok_or_else(|| format!("{letter}: \"{name}\" is not a mark from 0 to 10"))?;
        }
        let note = result["note"].as_str().unwrap_or_default().trim();
        if note.is_empty() {
            return Err(format!("{letter} has no note"));
        }
        let mark = Mark {
            run: labels[at].1.clone(),
            label: letter.into(),
            marks,
            note: note.into(),
        };
        if found[at].replace(mark).is_some() {
            return Err(format!("{letter} is there twice"));
        }
    }
    found
        .into_iter()
        .zip(labels)
        .map(|(mark, (letter, _))| mark.ok_or_else(|| format!("{letter} is missing")))
        .collect()
}

/// The score of each run: the means over the passes, and how far their qualities are apart.
pub fn combine(passes: &[Vec<Mark>], runs: &[String]) -> Result<Vec<Score>, String> {
    if passes.is_empty() {
        return Ok(Vec::new());
    }
    runs.iter()
        .map(|run| {
            let marks = passes
                .iter()
                .map(|pass| {
                    pass.iter()
                        .find(|m| &m.run == run)
                        .ok_or_else(|| format!("a pass has no marks for {run}"))
                })
                .collect::<Result<Vec<&Mark>, String>>()?;
            let mean = |of: &dyn Fn(&Mark) -> f64| {
                round(marks.iter().map(|&m| of(m)).sum::<f64>() / marks.len() as f64)
            };
            let qualities: Vec<f64> = marks.iter().map(|m| m.quality()).collect();
            let highest = qualities.iter().copied().fold(0.0, f64::max);
            let lowest = qualities.iter().copied().fold(100.0, f64::min);
            Ok(Score {
                run: run.clone(),
                shape: mean(&|m| m.marks[0]),
                joins: mean(&|m| m.marks[1]),
                materials: mean(&|m| m.marks[2]),
                details: mean(&|m| m.marks[3]),
                quality: mean(&Mark::quality),
                spread: round(highest - lowest),
                notes: marks.iter().map(|m| m.note.clone()).collect(),
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn labels(runs: [&str; 2]) -> Vec<(String, String)> {
        ["A", "B"]
            .into_iter()
            .zip(runs)
            .map(|(letter, run)| (letter.to_string(), run.to_string()))
            .collect()
    }

    fn result(letter: &str, marks: [f64; 4]) -> Value {
        json!({ "label": letter, "shape": marks[0], "joins": marks[1], "materials": marks[2],
                "details": marks[3], "note": format!("about {letter}") })
    }

    #[test]
    fn letters_go_back_to_the_runs_of_their_pass() {
        let first = parse(
            &json!({ "results": [result("B", [2.0; 4]), result("A", [10.0, 0.0, 0.0, 0.0])] }),
            &labels(["x", "y"]),
        )
        .unwrap();
        // The second pass gave the letters the other way round.
        let second = parse(
            &json!({ "results": [result("A", [4.0; 4]), result("B", [8.0, 0.0, 0.0, 0.0])] }),
            &labels(["y", "x"]),
        )
        .unwrap();
        let scores = combine(&[first, second], &["x".into(), "y".into()]).unwrap();
        let x = &scores[0];
        // x: 40 and 32; y: 20 and 40.
        assert_eq!(
            (x.shape, x.joins, x.quality, x.spread),
            (9.0, 0.0, 36.0, 8.0)
        );
        assert_eq!(x.notes, ["about A", "about B"]);
        assert_eq!((scores[1].quality, scores[1].spread), (30.0, 20.0));
    }

    #[test]
    fn an_answer_that_does_not_fit_is_refused() {
        let good = result("A", [5.0; 4]);
        let other = result("B", [5.0; 4]);
        let mut high = result("B", [5.0; 4]);
        high["joins"] = json!(10.1);
        let mut silent = result("B", [5.0; 4]);
        silent["note"] = json!(" ");
        for wrong in [
            json!({}),
            json!({ "results": "all good" }),
            json!({ "results": [good] }),
            json!({ "results": [good, good] }),
            json!({ "results": [good, other, result("C", [5.0; 4])] }),
            json!({ "results": [good, high] }),
            json!({ "results": [good, silent] }),
        ] {
            assert!(parse(&wrong, &labels(["x", "y"])).is_err(), "{wrong}");
        }
        assert!(parse(&json!({ "results": [good, other] }), &labels(["x", "y"])).is_ok());
    }
}
