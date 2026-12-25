//! The grades and texts of a judgement by their place, and what becomes of them when two windows write.

use bench::{Grade, Judgement, RunNote, VersionNote};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Better,
    Worse,
}

/// What the owner writes, piece by piece. Ids of runs and versions.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Field {
    Grade(String),
    Run(String, Side),
    Version(String, Side),
    Overall,
}

impl Field {
    /// "" for a grade, which is no text.
    pub fn text<'a>(&self, of: &'a Judgement) -> &'a str {
        let pick = |side: &Side, better: &'a str, worse: &'a str| match side {
            Side::Better => better,
            Side::Worse => worse,
        };
        match self {
            Self::Grade(_) => "",
            Self::Overall => &of.overall,
            Self::Run(id, side) => {
                let note = of.runs.iter().find(|n| n.run == *id);
                note.map_or("", |n| pick(side, &n.better, &n.worse))
            }
            Self::Version(id, side) => {
                let note = of.versions.iter().find(|n| n.version == *id);
                note.map_or("", |n| pick(side, &n.better, &n.worse))
            }
        }
    }

    /// A note without any text goes, so that writing and deleting leaves nothing to save.
    pub fn write(&self, to: &mut Judgement, text: &str) {
        match self {
            Self::Grade(_) => {}
            Self::Overall => to.overall = text.to_owned(),
            Self::Run(id, side) => {
                let at = to.runs.iter().position(|n| n.run == *id);
                let at = at.unwrap_or_else(|| {
                    to.runs.push(RunNote {
                        run: id.clone(),
                        ..RunNote::default()
                    });
                    to.runs.len() - 1
                });
                let note = &mut to.runs[at];
                match side {
                    Side::Better => note.better = text.to_owned(),
                    Side::Worse => note.worse = text.to_owned(),
                }
                to.runs
                    .retain(|n| !n.better.is_empty() || !n.worse.is_empty());
            }
            Self::Version(id, side) => {
                let at = to.versions.iter().position(|n| n.version == *id);
                let at = at.unwrap_or_else(|| {
                    to.versions.push(VersionNote {
                        version: id.clone(),
                        ..VersionNote::default()
                    });
                    to.versions.len() - 1
                });
                let note = &mut to.versions[at];
                match side {
                    Side::Better => note.better = text.to_owned(),
                    Side::Worse => note.worse = text.to_owned(),
                }
                to.versions
                    .retain(|n| !n.better.is_empty() || !n.worse.is_empty());
            }
        }
    }

    pub fn copy(&self, from: &Judgement, to: &mut Judgement) {
        match self {
            Self::Grade(run) => set_grade(to, run, from.grade(run)),
            _ => self.write(to, self.text(from)),
        }
    }

    pub fn is_same(&self, a: &Judgement, b: &Judgement) -> bool {
        match self {
            Self::Grade(run) => a.grade(run) == b.grade(run),
            _ => self.text(a) == self.text(b),
        }
    }
}

/// `None` takes the grade back.
pub fn set_grade(of: &mut Judgement, run: &str, grade: Option<u8>) {
    of.grades.retain(|g| g.run != run);
    of.grades.extend(grade.map(|grade| Grade {
        run: run.to_owned(),
        grade,
    }));
}

/// Every field one of them has something in.
fn fields(all: [&Judgement; 2]) -> Vec<Field> {
    let mut fields = vec![Field::Overall];
    let both = [Side::Better, Side::Worse];
    for judgement in all {
        let grades = judgement.grades.iter();
        let grades = grades.map(|g| Field::Grade(g.run.clone()));
        let runs = judgement.runs.iter();
        let runs = runs.flat_map(|n| both.map(|side| Field::Run(n.run.clone(), side)));
        let versions = judgement.versions.iter();
        let versions =
            versions.flat_map(|n| both.map(|side| Field::Version(n.version.clone(), side)));
        for field in grades.chain(runs).chain(versions) {
            if !fields.contains(&field) {
                fields.push(field);
            }
        }
    }
    fields
}

/// Whether `a` holds the same grades and texts as `b`.
pub fn is_same(a: &Judgement, b: &Judgement) -> bool {
    fields([a, b]).iter().all(|f| f.is_same(a, b))
}

/// `mine` was written from `base` while another window saved `theirs`. Gives both together, and the fields that both
/// changed: in these `mine` stays, until the owner chooses.
pub fn merge(base: &Judgement, mine: &Judgement, theirs: &Judgement) -> (Judgement, Vec<Field>) {
    let mut merged = theirs.clone();
    let mut disputed = Vec::new();
    for field in fields([base, mine]) {
        // A field only `theirs` has is not mine, and comes along.
        if field.is_same(mine, base) || field.is_same(mine, theirs) {
            continue;
        }
        // Submitted grades are fixed.
        if matches!(field, Field::Grade(_)) && theirs.ranked.is_some() {
            continue;
        }
        field.copy(mine, &mut merged);
        if !field.is_same(theirs, base) {
            disputed.push(field);
        }
    }
    (merged, disputed)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn written(texts: &[(&str, &str)]) -> Judgement {
        let mut judgement = Judgement::default();
        for (run, text) in texts {
            Field::Run((*run).into(), Side::Better).write(&mut judgement, text);
        }
        judgement
    }

    #[test]
    fn only_what_both_changed_is_disputed_and_nothing_typed_is_lost() {
        let base = written(&[("a", "one"), ("b", "two"), ("c", "three")]);
        let mine = written(&[("a", "mine"), ("b", "two"), ("c", "my three"), ("d", "new")]);
        let mut theirs = written(&[("a", "theirs"), ("b", "their two"), ("c", "three")]);
        theirs.changed = 7;
        theirs.overall = "all".into();
        let (merged, disputed) = merge(&base, &mine, &theirs);
        assert_eq!(disputed, [Field::Run("a".into(), Side::Better)]);
        let mut expected = written(&[
            ("a", "mine"),
            ("b", "their two"),
            ("c", "my three"),
            ("d", "new"),
        ]);
        expected.changed = 7;
        expected.overall = "all".into();
        assert!(is_same(&merged, &expected), "{merged:?}");
        assert_eq!(merged.changed, 7);
        // Deleting is a change too, and the note goes with its last text.
        let mine = written(&[("b", "two"), ("c", "three")]);
        let (merged, disputed) = merge(&base, &mine, &base);
        assert!(disputed.is_empty() && merged.runs.len() == 2);
    }

    #[test]
    fn each_grade_is_merged_by_itself_and_submitted_ones_stay() {
        let graded = |grades: &[(&str, u8)]| {
            let mut judgement = Judgement::default();
            for (run, grade) in grades {
                set_grade(&mut judgement, run, Some(*grade));
            }
            judgement
        };
        let base = graded(&[("a", 5), ("b", 5), ("c", 5)]);
        // `a` in both, `b` here, `c` there, and `d` taken back again.
        let mut mine = graded(&[("a", 8), ("b", 2), ("c", 5), ("d", 1)]);
        set_grade(&mut mine, "d", None);
        let theirs = graded(&[("a", 6), ("b", 5), ("c", 9)]);
        let (merged, disputed) = merge(&base, &mine, &theirs);
        assert_eq!(disputed, [Field::Grade("a".into())]);
        assert!(is_same(&merged, &graded(&[("a", 8), ("b", 2), ("c", 9)])));

        let submitted = Judgement {
            ranked: Some(1),
            ..theirs
        };
        let (merged, disputed) = merge(&base, &mine, &submitted);
        assert_eq!((merged.grades, disputed), (submitted.grades, vec![]));
    }
}
