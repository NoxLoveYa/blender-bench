//! The dialog that makes a new version.

use std::cell::{Cell, RefCell};

use bench::{Provider, SkillCommit, Skills, Version};
use slint::{ComponentHandle as _, ModelRc};

use super::models;
use crate::App;
use crate::source::Source;
use crate::ui::{MenuRow, NewVersion};
use crate::words::{self, EFFORTS};

/// The rows of the picker of skills before the commits: none, as they are now, the title of the commits.
const BEFORE_COMMITS: usize = 3;
/// What a new version starts with.
const MODEL: &str = "claude-opus-5-6";

#[derive(Default)]
pub struct State {
    /// The id.
    model: Cell<&'static str>,
    effort: Cell<usize>,
    /// The row in the picker.
    skills: Cell<usize>,
    commits: RefCell<Vec<SkillCommit>>,
    /// Why there are none.
    trouble: RefCell<String>,
    /// The user wrote the name.
    named: Cell<bool>,
}

pub fn connect(app: &App) {
    let window = app.window();
    let new = window.global::<NewVersion>();
    let this = app.clone();
    new.on_asked(move || ask(&this));
    let this = app.clone();
    new.on_title_edited(move |_| this.version().named.set(true));
    let this = app.clone();
    new.on_model_picked(move |i| {
        if let Some(model) = models::at(i) {
            this.version().model.set(model.id);
        }
        draw(&this);
    });
    let this = app.clone();
    new.on_effort_picked(move |i| {
        this.version().effort.set(i as usize);
        draw(&this);
    });
    let this = app.clone();
    new.on_skills_picked(move |i| {
        this.version().skills.set(i as usize);
        draw(&this);
    });
    let this = app.clone();
    new.on_saved(move || save(&this));
    let this = app.clone();
    new.on_cancelled(move || this.window().global::<NewVersion>().set_open(false));
}

fn ask(app: &App) {
    let state = app.version();
    state.model.set(MODEL);
    // High.
    state.effort.set(2);
    state.skills.set(1);
    state.named.set(false);
    draw(app);
    app.window().global::<NewVersion>().set_open(true);
    app.work(
        |source| source.commits(),
        |app, commits| {
            let (commits, trouble) =
                commits.map_or_else(|e| (Vec::new(), e), |c| (c, String::new()));
            app.version().commits.replace(commits);
            app.version().trouble.replace(trouble);
            draw(app);
        },
    );
}

fn skills(state: &State) -> Skills {
    match state.skills.get() {
        0 => Skills::None,
        row => {
            let commits = state.commits.borrow();
            let commit = row.checked_sub(BEFORE_COMMITS).and_then(|i| commits.get(i));
            commit.map_or(Skills::WorkingCopy, |c| Skills::Commit(c.hash.clone()))
        }
    }
}

/// As it is chosen, without a name.
fn chosen(state: &State) -> Version {
    Version {
        id: String::new(),
        title: String::new(),
        model: state.model.get().into(),
        effort: EFFORTS[state.effort.get()].1.into(),
        skills: skills(state),
    }
}

fn names(all: &[(&str, &str)], checked: usize) -> ModelRc<MenuRow> {
    let row = |(i, (name, _)): (usize, &(&str, &str))| MenuRow {
        text: (*name).into(),
        checked: i == checked,
        ..MenuRow::default()
    };
    ModelRc::from(
        all.iter()
            .enumerate()
            .map(row)
            .collect::<Vec<_>>()
            .as_slice(),
    )
}

fn draw(app: &App) {
    let state = app.version();
    let window = app.window();
    let new = window.global::<NewVersion>();
    let model = state.model.get();
    new.set_models(ModelRc::from(models::rows(Some(model)).as_slice()));
    new.set_model(words::model(model).into());
    new.set_model_line(words::builds_on(Provider::of(model)).into());
    new.set_efforts(names(&EFFORTS, state.effort.get()));
    new.set_effort(EFFORTS[state.effort.get()].0.into());

    let commits = state.commits.borrow();
    let row = |text: &str, sub: String| MenuRow {
        text: text.into(),
        sub: sub.into(),
        ..MenuRow::default()
    };
    let mut rows = vec![
        row("No skills", "The model alone".into()),
        row(
            "As they are now",
            "With changes that are not committed".into(),
        ),
    ];
    if !commits.is_empty() {
        rows.push(MenuRow {
            heading: true,
            ..row("Commits", String::new())
        });
    }
    rows.extend(commits.iter().map(|c| {
        row(
            &c.subject,
            format!("{}, {}", words::short_hash(&c.hash), c.date),
        )
    }));
    let checked = state.skills.get().min(rows.len() - 1);
    rows[checked].checked = true;
    let trouble = state.trouble.borrow();
    new.set_skill(rows[checked].text.clone());
    new.set_skill_line(match (&*trouble, checked) {
        (trouble, _) if !trouble.is_empty() => {
            format!("No commits to choose from: {trouble}").into()
        }
        (_, 0) => "The model works alone.".into(),
        (_, 1) => "The files are copied when a benchmark starts.".into(),
        _ => rows[checked].sub.clone(),
    });
    new.set_skills(ModelRc::from(rows.as_slice()));
    if !state.named.get() {
        new.set_title(words::version(&chosen(state)).into());
    }
}

fn save(app: &App) {
    let window = app.window();
    let new = window.global::<NewVersion>();
    let title = new.get_title().trim().to_owned();
    if title.is_empty() {
        return;
    }
    let taken = app.data(|d| d.versions.iter().map(|v| v.id.clone()).collect::<Vec<_>>());
    let version = Version {
        title,
        ..chosen(app.version())
    };
    new.set_open(false);
    app.work(
        move |source| add(source, version, taken),
        |app, added| match added {
            Ok(id) => app.read_choices(Some(id)),
            // As it was filled in.
            Err(trouble) => {
                app.window().global::<NewVersion>().set_open(true);
                app.kit().error(&trouble);
            }
        },
    );
}

/// Under the first free id, which it gives. Another window may take one between the choice and the write.
fn add(source: &dyn Source, mut version: Version, mut taken: Vec<String>) -> bench::Result<String> {
    loop {
        version.id = free_id(&version.title, &taken);
        let Err(trouble) = source.add_version(&version) else {
            return Ok(version.id);
        };
        let Ok(now) = source.versions() else {
            return Err(trouble);
        };
        taken = now.into_iter().map(|v| v.id).collect();
        if !is_taken(&version.id, &taken) {
            return Err(trouble);
        }
    }
}

/// As Windows compares file names.
fn is_taken(id: &str, taken: &[String]) -> bool {
    taken.iter().any(|t| t.eq_ignore_ascii_case(id))
}

/// A plain file name from the title that no other version has.
fn free_id(title: &str, taken: &[String]) -> String {
    let mut id = String::new();
    for letter in title.chars().take(60) {
        if letter.is_ascii_alphanumeric() {
            id.push(letter.to_ascii_lowercase());
        } else if !id.is_empty() && !id.ends_with('-') {
            id.push('-');
        }
    }
    let id = id.trim_end_matches('-');
    let id = if id.is_empty() { "version" } else { id };
    let is_free = |id: &String| !is_taken(id, taken);
    let numbered = (2..).map(|n| format!("{id}-{n}"));
    std::iter::once(id.to_owned())
        .chain(numbered)
        .find(is_free)
        .expect("the numbers do not end")
}

#[cfg(test)]
mod tests {
    use super::free_id;

    #[test]
    fn an_id_is_a_plain_name_of_its_own() {
        assert_eq!(
            free_id("Opus 5.6, high effort!", &[]),
            "opus-5-6-high-effort"
        );
        assert_eq!(free_id("Opus", &["opus".into(), "opus-2".into()]), "opus-3");
        assert_eq!(free_id("模型", &[]), "version");
    }
}
