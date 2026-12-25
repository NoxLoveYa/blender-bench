//! A new benchmark: what is chosen for it, and its start.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::SystemTime;

use bench::{MOST_MINUTES, NewExperiment};
use slint::{ComponentHandle as _, ModelRc, VecModel};

use super::{first_reference, review, update};
use crate::App;
use crate::app::Ask;
use crate::pictures::Want;
use crate::preferences::Reviewing;
use crate::ui::{CaseItem, New, Screen, VersionItem};
use crate::words;
use bench::Provider;
use bench::figures::longest_minutes;

/// As the choice is remembered.
const FIRST: &str = "first";

#[derive(Default)]
pub struct State {
    cases: Rc<VecModel<CaseItem>>,
    versions: Rc<VecModel<VersionItem>>,
    size: Cell<(u32, u32)>,
    form: RefCell<Form>,
    /// It is being made.
    starting: Cell<bool>,
}

struct Form {
    /// The ids; places in a list change when it is read again.
    case: String,
    versions: Vec<String>,
    repeats: u32,
    parallel: u32,
    /// As written; empty: those of the case.
    minutes: String,
    /// Until the user writes one, it follows the choices.
    title: Option<String>,
    review: Reviewing,
    /// The results stay hidden until the user ranked them.
    human_first: bool,
}

impl Default for Form {
    fn default() -> Self {
        Self {
            case: String::new(),
            versions: Vec::new(),
            repeats: 3,
            parallel: 2,
            minutes: String::new(),
            title: None,
            review: Reviewing::default(),
            human_first: false,
        }
    }
}

pub fn connect(app: &App) {
    let window = app.window();
    let new = window.global::<New>();
    new.set_cases(ModelRc::from(app.form().cases.clone()));
    new.set_versions(ModelRc::from(app.form().versions.clone()));
    let this = app.clone();
    new.on_case_picked(move |i| {
        if let Some(id) = this.data(|d| d.cases.get(i as usize).map(|c| c.id.clone())) {
            change(&this, |form| {
                if form.case != id {
                    form.case = id;
                    form.minutes.clear();
                }
            });
        }
    });
    let this = app.clone();
    new.on_version_toggled(move |i| {
        if let Some(id) = this.data(|d| d.versions.get(i as usize).map(|v| v.id.clone())) {
            change(&this, |form| {
                match form.versions.iter().position(|v| *v == id) {
                    Some(at) => drop(form.versions.remove(at)),
                    None => form.versions.push(id),
                }
            });
        }
    });
    let this = app.clone();
    new.on_version_remove_asked(move |i| ask_to_remove(&this, i as usize));
    let this = app.clone();
    new.on_repeats_picked(move |n| change(&this, |form| form.repeats = n as u32));
    let this = app.clone();
    new.on_parallel_picked(move |n| change(&this, |form| form.parallel = n as u32));
    let this = app.clone();
    new.on_minutes_edited(move |minutes| change(&this, |form| form.minutes = minutes.into()));
    let this = app.clone();
    new.on_title_edited(move |title| change(&this, |form| form.title = Some(title.into())));
    let this = app.clone();
    new.on_reviewer_picked(move |i| {
        change(&this, |form| review::pick_model(&mut form.review, i));
        review::remember(&this, this.form().form.borrow().review.clone());
    });
    let this = app.clone();
    new.on_reviewer_effort_picked(move |i| {
        change(&this, |form| review::pick_effort(&mut form.review, i));
        review::remember(&this, this.form().form.borrow().review.clone());
    });
    let this = app.clone();
    new.on_own_picked(move |i| {
        change(&this, |form| form.human_first = i == 1);
        this.remember(this.last_first(), if i == 1 { FIRST } else { "later" });
    });
    let this = app.clone();
    new.on_started(move || start(&this));
    let this = app.clone();
    new.on_folder_asked(move || this.open_cases_folder());
    let this = app.clone();
    new.on_sized(move |width, height| {
        if this.form().size.replace((width as u32, height as u32)) != (width as u32, height as u32)
        {
            draw(&this);
        }
    });
}

fn ask_to_remove(app: &App, i: usize) {
    let Some((id, title)) = app.data(|d| {
        let version = d.versions.get(i)?;
        Some((version.id.clone(), version.title.clone()))
    }) else {
        return;
    };
    let ask = Ask {
        title: "Remove this version?",
        text: &format!(
            "\"{title}\" can't be chosen for new benchmarks any more. The benchmarks made with it stay as they are."
        ),
        main: "Remove",
        cancel: "Cancel",
        ..Ask::default()
    };
    app.ask(&ask, move |app, _| {
        app.work(
            move |source| source.remove_version(&id),
            |app, removed| {
                if let Err(trouble) = removed {
                    app.kit().error(&trouble);
                }
                app.read_choices(None);
            },
        );
    });
}

/// The minutes the user wrote, if any; `Err` when they are no number of minutes.
fn written_minutes(form: &Form) -> Result<Option<u32>, ()> {
    match form.minutes.trim() {
        "" => Ok(None),
        text => match text.parse() {
            Ok(minutes) if (1..=MOST_MINUTES).contains(&minutes) => Ok(Some(minutes)),
            _ => Err(()),
        },
    }
}

fn change(app: &App, change: impl FnOnce(&mut Form)) {
    change(&mut app.form().form.borrow_mut());
    draw(app);
}

/// The choices of the last visit stay; the lists are read again, for a case that was added since. The reviewer and when
/// the user ranks are those chosen last in any window.
pub fn entered(app: &App) {
    {
        let mut form = app.form().form.borrow_mut();
        form.review = app.last_reviewer().get();
        form.human_first = app.last_first().get() == FIRST;
    }
    app.read_choices(None);
}

/// `check`: a version that was just made.
pub fn choices_read(app: &App, check: Option<String>) {
    {
        let mut form = app.form().form.borrow_mut();
        form.versions.extend(check);
        app.data(|data| {
            if !data.cases.iter().any(|c| c.id == form.case) {
                form.case = data.cases.first().map(|c| c.id.clone()).unwrap_or_default();
            }
            form.versions
                .retain(|id| data.versions.iter().any(|v| v.id == *id));
        });
    }
    draw(app);
}

fn wants(app: &App) -> Vec<Option<Want>> {
    let (width, height) = app.form().size.get();
    let dir = app.cases_dir();
    app.data(|data| {
        let want = |case: &bench::Case| {
            let path = dir.join(&case.id).join(first_reference(case)?);
            // The card crops.
            (width > 0).then_some(Want {
                path,
                width,
                height,
                padded: true,
            })
        };
        data.cases.iter().map(want).collect()
    })
}

pub fn draw(app: &App) {
    app.want(wants(app).into_iter().flatten().collect());
    draw_cases(app);

    let window = app.window();
    let new = window.global::<New>();
    let form = app.form().form.borrow();
    let versions = app.data(|data| {
        let item = |version: &bench::Version| VersionItem {
            title: version.title.as_str().into(),
            line: words::version(version).into(),
            checked: form.versions.contains(&version.id),
        };
        data.versions.iter().map(item).collect()
    });
    update(&app.form().versions, versions);

    new.set_review(app.data(|data| {
        let chosen = data.versions.iter();
        let chosen: Vec<_> = chosen
            .filter(|v| form.versions.contains(&v.id))
            .cloned()
            .collect();
        review::choice(&form.review, &chosen, true)
    }));

    new.set_own(i32::from(form.human_first));
    new.set_own_line(words::when_to_rank(form.human_first).into());

    let (at, of_case) = app.data(|data| {
        let at = data.cases.iter().position(|c| c.id == form.case);
        (at, at.map_or(0, |at| data.cases[at].minutes))
    });
    new.set_case(at.map_or(-1, |at| at as i32));
    new.set_repeats(form.repeats as i32);
    new.set_parallel(form.parallel as i32);
    let written = written_minutes(&form);
    let minutes = written.unwrap_or_default().unwrap_or(of_case);
    if new.get_minutes() != form.minutes.as_str() {
        new.set_minutes(form.minutes.as_str().into());
    }
    new.set_case_minutes(of_case.to_string().into());
    new.set_minutes_line(match written {
        Err(()) => format!("Write a number from 1 to {MOST_MINUTES}.").into(),
        Ok(_) if at.is_none() => "".into(),
        Ok(_) => format!("The case says {of_case}.").into(),
    });
    let title = title(app, &form);
    if new.get_title() != title.as_str() {
        new.set_title(title.as_str().into());
    }

    let builds = form.versions.len() as u32 * form.repeats;
    new.set_builds(if builds == 0 {
        "No builds yet".into()
    } else {
        words::builds(builds).into()
    });
    new.set_longest(match builds {
        0 => "Choose one version or more.".into(),
        _ if written.is_err() => "Correct the minutes first.".into(),
        _ => {
            // The PC runs no more than its limit, whatever is chosen.
            let limit = app.data(|data| data.limit);
            let at_once = limit.map_or(form.parallel, |limit| form.parallel.min(limit));
            let longest = words::minutes(longest_minutes(builds, at_once, minutes));
            format!(
                "At most {longest} of building, when every build takes its whole {}. Pictures, reviews and waiting for other benchmarks come on top.",
                words::minutes(minutes)
            )
            .into()
        }
    });
    let of = |provider: Provider| {
        app.data(|data| {
            let chosen = data
                .versions
                .iter()
                .filter(|v| form.versions.contains(&v.id));
            let paid = chosen.filter(|v| Provider::of(&v.model) == Some(provider));
            paid.count() as u32 * form.repeats
        })
    };
    new.set_spends(words::spends(of(Provider::Claude), of(Provider::OpenAi)).into());
    let why_not = if app.form().starting.get() {
        "The files are being copied"
    } else if at.is_none() {
        "Choose a case first"
    } else if builds == 0 {
        "Choose a version first"
    } else if written.is_err() {
        "Correct the minutes first"
    } else if title.trim().is_empty() {
        "Give the benchmark a title first"
    } else {
        ""
    };
    new.set_why_not(why_not.into());
    new.set_ready(why_not.is_empty());
}

pub fn draw_cases(app: &App) {
    let pictures = wants(app)
        .into_iter()
        .map(|want| want.and_then(|w| app.picture(&w)).unwrap_or_default());
    let rows = app.data(|data| {
        let item = |(case, picture): (&bench::Case, crate::pictures::Shown)| CaseItem {
            title: case.title.as_str().into(),
            note: words::minutes(case.minutes).into(),
            has_reference: first_reference(case).is_some(),
            picture: picture.image,
        };
        data.cases.iter().zip(pictures).map(item).collect()
    });
    update(&app.form().cases, rows);
}

/// The user's, else one from the choices.
fn title(app: &App, form: &Form) -> String {
    if let Some(title) = &form.title {
        return title.clone();
    }
    app.data(|data| {
        let case = data
            .cases
            .iter()
            .find(|c| c.id == form.case)
            .map_or("", |c| c.title.as_str());
        let chosen = data
            .versions
            .iter()
            .filter(|v| form.versions.contains(&v.id));
        let versions = words::list(chosen.map(|v| v.title.as_str()));
        if versions.is_empty() {
            case.into()
        } else {
            format!("{case}, {versions}")
        }
    })
}

fn start(app: &App) {
    // Making it takes a while: a stop that comes before it starts must win.
    let asked = SystemTime::now();
    let new = {
        let form = app.form().form.borrow();
        // In the order of the list, not of the clicks.
        let versions = app.data(|data| {
            let ids = data.versions.iter().map(|v| v.id.clone());
            ids.filter(|id| form.versions.contains(id)).collect()
        });
        NewExperiment {
            title: title(app, &form).trim().into(),
            case: form.case.clone(),
            versions,
            repeats: form.repeats,
            parallel: form.parallel,
            // Not ready with wrong ones.
            minutes: written_minutes(&form).unwrap_or_default(),
            by: String::new(),
            review: (!form.review.off).then(|| form.review.reviewer.clone()),
            human_first: form.human_first,
        }
    };
    app.form().starting.set(true);
    draw(app);
    app.create(new, move |app, made| {
        app.form().starting.set(false);
        match made {
            Ok(id) => {
                app.form().form.replace(Form::default());
                app.open_at(&id, Screen::Runs);
                app.start(id, asked);
            }
            Err(trouble) => {
                app.kit().error(&trouble);
                draw(app);
            }
        }
    });
}
