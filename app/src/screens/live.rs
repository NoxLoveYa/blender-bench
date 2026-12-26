//! What each agent does now: the page that stands for a blind benchmark while it runs, and the line and the picture of a
//! build in Runs.
//! The page shows what the agents render and the models they made, so nothing on it may tell whose it is: no version,
//! run, file or word of an agent, no number of a result, and not the order of the runs either.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::hash::{BuildHasher as _, RandomState};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use bench::figures::Counts;
use bench::{Activity, Experiment, Run, State as RunState};
use slint::{ComponentHandle as _, Model as _, ModelRc, VecModel};

use super::{rank, runs, update, update_by};
use crate::App;
use crate::pictures::{self, Loaded, Shown};
use crate::source::Source;
use crate::ui::{Live, LiveAgent, Screen};
use crate::viewport::{self, Arrangement, Outline, SoFar};
use crate::words;

/// A build, by its run and its start: one that is built again is another one.
type Build = (String, Option<u64>);
/// Of a place for a picture, in pixels of the screen.
type Size = (u32, u32);

/// What the looks at a build brought.
struct Seen {
    activity: Activity,
    /// Its latest render, and the size it was made for.
    render: Option<(Shown, Size)>,
    /// The one before, which fades out.
    before: Shown,
    /// The latest one lies in the second layer of its viewport.
    turned: bool,
    /// The latest model that it wrote so far, while the page is open.
    model: Option<SoFar>,
    /// Its models were looked at since the page was opened: only newer ones are news.
    follows: bool,
}

/// Which build has which place, in this window only.
#[derive(Default)]
struct Places {
    /// The runs, by their places. The number of a place says nothing of its run.
    order: Vec<String>,
    seen: HashMap<Build, Seen>,
}

/// What a look brought of one build.
type Look = (Build, Activity, Option<Loaded>, Option<SoFar>);

impl Places {
    /// Every run has its place from the start, by chance, and keeps it. What was seen goes, but that of the `shown`.
    fn settle(&mut self, runs: &[&str], shown: &[Build]) {
        self.seen.retain(|build, _| shown.contains(build));
        self.order.retain(|run| runs.contains(&run.as_str()));
        let is_new = |run: &&&str| !self.order.iter().any(|known| known == **run);
        let mut new: Vec<_> = runs.iter().filter(is_new).collect();
        while !new.is_empty() {
            self.order.push((*new.swap_remove(any(new.len()))).into());
        }
    }

    /// A look may come late: what it says of a build that is not shown any more is dropped.
    fn answered(&mut self, looks: Vec<Look>, shown: &[Build], size: Size) {
        for (build, activity, render, model) in looks {
            if !shown.contains(&build) {
                continue;
            }
            let seen = self.seen.entry(build).or_insert_with(|| Seen {
                activity: activity.clone(),
                render: None,
                before: Shown::default(),
                turned: false,
                model: None,
                follows: false,
            });
            seen.activity = activity;
            seen.follows = true;
            if model.is_some() {
                seen.model = model;
            }
            if let Some(render) = render {
                let before = seen.render.replace((render.into(), size));
                seen.before = before.map(|(shown, _)| shown).unwrap_or_default();
                seen.turned = !seen.turned;
            }
        }
    }

    /// The copy of a build that is over is the viewport's alone, until the model of the build is drawn there.
    fn over(&mut self, runs: &[Run]) {
        for run in runs.iter().filter(|r| viewport::is_over(r)) {
            if let Some(seen) = self.seen.get_mut(&build(run)) {
                seen.model = None;
            }
        }
    }

    /// Those of which only a newer model is news.
    fn followed(&self) -> HashSet<Build> {
        let followed = self.seen.iter().filter(|(_, seen)| seen.follows);
        followed.map(|(build, _)| build.clone()).collect()
    }

    /// The page is left, or nothing can draw: no copy of a model stays for it.
    fn let_go(&mut self) {
        for seen in self.seen.values_mut() {
            seen.model = None;
            seen.follows = false;
        }
    }

    /// Those of which only a newer render is of use. One that was made for a smaller place is read again.
    fn known(&self, size: Size) -> HashSet<Build> {
        let is_known = |seen: &Seen| match seen.render {
            Some((_, of)) => of.0 >= size.0 && of.1 >= size.1,
            None => true,
        };
        let known = self.seen.iter().filter(|(_, seen)| is_known(seen));
        known.map(|(build, _)| build.clone()).collect()
    }
}

/// Any number below `of`.
fn any(of: usize) -> usize {
    RandomState::new().hash_one(of) as usize % of
}

#[derive(Default)]
pub struct State {
    agents: Rc<VecModel<LiveAgent>>,
    places: RefCell<Places>,
    /// Of a viewport.
    size: Cell<Size>,
    /// The place whose build is shown alone, from 0.
    large: Cell<Option<usize>>,
    /// Of the look that is under way, so that no other one is queued: set when the page it is for was left.
    looking: RefCell<Option<Arc<AtomicBool>>>,
}

impl State {
    /// What the look under way has not begun is of no use any more, nor are the models.
    fn leave(&self) {
        if let Some(left) = self.looking.borrow().as_ref() {
            left.store(true, Ordering::SeqCst);
        }
        self.places.borrow_mut().let_go();
    }
}

pub fn connect(app: &App) {
    let window = app.window();
    let live = window.global::<Live>();
    live.set_agents(ModelRc::from(app.live().agents.clone()));
    let this = app.clone();
    live.on_sized(move |width, height| {
        // A window that is being resized waits for the next second.
        if this.live().size.replace((width as u32, height as u32)).0 == 0 {
            look(&this);
        }
    });
    let this = app.clone();
    live.on_opened(move |i| show_large(&this, usize::try_from(i).ok()));
    let this = app.clone();
    live.on_stepped(move |by| step(&this, by as isize));
    let this = app.clone();
    live.on_key(move |text, shift, control| key(&this, &text, shift, control));
}

/// Whether the page stands in place of the open screen.
pub fn shows(app: &App) -> bool {
    let screen = app.screen();
    app.data(|data| {
        let running = data.opened().filter(|e| data.is_running(&e.id));
        running.is_some_and(|e| match screen {
            Screen::Compare | Screen::Runs | Screen::Ranking => e.hides_names(),
            Screen::Rank => e.hides_names() && !rank::is_ready(e),
            _ => false,
        })
    })
}

/// This build alone, or all of them.
fn show_large(app: &App, place: Option<usize>) {
    let state = app.live();
    let opens = |i: &usize| state.agents.row_data(*i).is_some_and(|a| a.opens);
    if place.is_none_or(|i| opens(&i)) && state.large.replace(place) != place {
        draw(app);
        load(app);
    }
}

/// The next build that has something to show.
fn step(app: &App, by: isize) {
    let Some(at) = app.live().large.get() else {
        return;
    };
    let agents = &app.live().agents;
    let count = agents.row_count() as isize;
    let next = (1..count).map(|i| (at as isize + i * by).rem_euclid(count) as usize);
    let mut next = next.filter(|i| agents.row_data(*i).is_some_and(|a| a.opens));
    if let Some(next) = next.next() {
        show_large(app, Some(next));
    }
}

/// As in the user's own ranking, where a letter stands for a number.
fn key(app: &App, text: &str, shift: bool, control: bool) -> bool {
    use slint::platform::Key;
    let is = |key: Key| text == slint::SharedString::from(key).as_str();
    if viewport::key(app, text, shift, control) {
        return true;
    }
    let is_large = app.live().large.get().is_some();
    if control {
        return false;
    }
    if is_large && (is(Key::LeftArrow) || is(Key::RightArrow)) {
        step(app, if is(Key::LeftArrow) { -1 } else { 1 });
        return true;
    }
    if is_large && is(Key::Escape) {
        show_large(app, None);
        return true;
    }
    let number = text.parse::<usize>().ok().filter(|n| *n > 0);
    if let Some(number) = number {
        show_large(app, Some(number - 1));
    }
    number.is_some()
}

/// Another benchmark is open now.
pub fn opened(app: &App) {
    // What is converted for the one before ends now, not once the new one is read.
    app.allow_converting(false);
    app.live().leave();
    app.live().places.take();
    app.live().large.take();
    app.window().global::<Live>().set_at(0.0);
}

fn is_at_work(run: &&Run) -> bool {
    run.outcome.state == RunState::Building
}

fn build(run: &Run) -> Build {
    (run.id.clone(), run.outcome.started)
}

/// The builds whose renders show: on the page of a blind one also those that are over.
fn shown(experiment: &Experiment) -> Vec<Build> {
    let is_blind = experiment.hides_names();
    let runs = experiment.runs.iter();
    let runs = runs.filter(|r| is_at_work(r) || is_blind && viewport::is_over(r));
    runs.map(build).collect()
}

/// What this build of the open benchmark does now, in words. `None` until a look brought it.
pub fn doing(app: &App, run: &Run) -> Option<String> {
    let places = app.live().places.borrow();
    let activity = &places.seen.get(&build(run))?.activity;
    let silence = words::silence(activity.heard, app.now());
    let now = words::step(activity.now);
    Some(if silence.is_empty() {
        now.into()
    } else {
        format!("{now}. {silence}")
    })
}

/// The latest render of this build of the open benchmark, while it is at work.
pub fn render(app: &App, run: &Run) -> Option<Shown> {
    let places = app.live().places.borrow();
    let (shown, _) = places.seen.get(&build(run))?.render.as_ref()?;
    Some(shown.clone())
}

/// The open benchmark, if this screen tells what its builds do and one is at work.
fn watched(app: &App) -> Option<Arc<Experiment>> {
    let screen = app.screen();
    app.data(|data| {
        let id = data.open.as_deref()?;
        let experiment = data.experiments.iter().find(|e| e.id == id)?;
        let tells = match screen {
            Screen::Runs => true,
            Screen::Compare | Screen::Ranking | Screen::Rank => experiment.hides_names(),
            _ => false,
        };
        let builds = experiment.runs.iter().any(|r| is_at_work(&r));
        let tells = tells && !experiment.hides_order();
        (tells && builds && data.is_running(id)).then(|| experiment.clone())
    })
}

/// Reads what the builds at work do and render, if the screen that is open tells it.
pub fn look(app: &App) {
    let watched = watched(app);
    // Before all else: when the page is left or cannot draw, or its benchmark is being stopped, a conversion ends at
    // once. It is allowed again only with no look under way: a late one, of the page before, could still ask for one.
    let is_changing = |e: &Arc<Experiment>| app.data(|d| d.is_changing(&e.id));
    let goes_on = watched.as_ref().is_some_and(|e| !is_changing(e));
    let may_convert = goes_on && shows(app) && !viewport::is_flat(app);
    if !may_convert || app.live().looking.borrow().is_none() {
        app.allow_converting(may_convert);
    }
    let Some(experiment) = watched else {
        return app.live().leave();
    };
    if app.live().looking.borrow().is_some() {
        return;
    }
    let id = experiment.id.clone();
    let size = if experiment.hides_names() {
        app.live().size.get()
    } else {
        app.runs().picture_size()
    };
    let known = app.live().places.borrow().known(size);
    // Models show only on the page of a blind one, and only in 3D.
    let followed = (experiment.hides_names() && !viewport::is_flat(app))
        .then(|| app.live().places.borrow().followed());
    let left = Arc::new(AtomicBool::new(false));
    app.live().looking.replace(Some(left.clone()));
    let was_left = left.clone();
    app.read_live(
        move |source| read(source, &experiment, &known, followed.as_ref(), size, &left),
        move |app, looks| {
            app.live().looking.take();
            if app.data(|d| d.open.as_deref() != Some(&id)) {
                return look(app);
            }
            let shown = app.data(|d| d.opened().map(shown).unwrap_or_default());
            let mut places = app.live().places.borrow_mut();
            places.answered(looks, &shown, size);
            // Left, or the graphics card lost, while it read them.
            if was_left.load(Ordering::SeqCst) || viewport::is_flat(app) {
                places.let_go();
            }
            drop(places);
            draw(app);
            if app.screen() == Screen::Runs {
                runs::draw(app);
            }
        },
    );
}

/// Off the UI thread. One render after the other, so that only one is in memory in its full size.
fn read(
    source: &dyn Source,
    experiment: &Experiment,
    known: &HashSet<Build>,
    followed: Option<&HashSet<Build>>,
    size: Size,
    left: &AtomicBool,
) -> Vec<Look> {
    let is_left = || left.load(Ordering::SeqCst);
    if is_left() {
        return Vec::new();
    }
    let mut activities = source.activity(experiment);
    let runs = experiment.runs.iter().filter(is_at_work);
    let look = |run: &Run| {
        let (build, (width, height)) = (build(run), size);
        let activity = activities.remove(&run.id)?;
        // Until its place is laid out nobody knows how large it is to be.
        let is_laid_out = width > 0 && height > 0;
        let render = (is_laid_out && !is_left())
            .then(|| source.render(run, !known.contains(&build), width.min(height)))
            .flatten()
            .and_then(|picture| pictures::fitted(picture, width, height));
        let model = followed.filter(|_| !is_left()).and_then(|followed| {
            let copy = source.model_so_far(run, !followed.contains(&build))?;
            // One that cannot be measured cannot be drawn: the one before it stays.
            let outline = Outline::read_until(copy.path(), &is_left).ok()?;
            Some((Arc::new(copy), outline))
        });
        Some((build, activity, render, model))
    };
    runs.filter_map(look).collect()
}

/// Gives the viewports what the builds have written so far.
fn give_models(app: &App) {
    let Some(experiment) = app.data(|d| d.opened().cloned()) else {
        return;
    };
    let places = app.live().places.borrow();
    let not_over = experiment.runs.iter().filter(|r| !viewport::is_over(r));
    let runs = not_over.map(|run| {
        let seen = places.seen.get(&build(run)).filter(|_| is_at_work(&run));
        (run.clone(), seen.and_then(|s| s.model.clone()))
    });
    let runs = runs.collect();
    drop(places);
    viewport::building(app, runs);
}

pub fn draw(app: &App) {
    let window = app.window();
    let live = window.global::<Live>();
    let state = app.live();
    if shows(app) && !viewport::is_flat(app) {
        give_models(app);
    }
    let stand = app.data(|data| {
        let mut places = state.places.borrow_mut();
        let running = data.opened().filter(|e| data.is_running(&e.id));
        if let Some(experiment) = running {
            // One that was left out counts for nothing.
            let runs = experiment.runs.iter();
            let runs = runs.filter(|r| r.outcome.state != RunState::LeftOut);
            let runs: Vec<_> = runs.map(|r| r.id.as_str()).collect();
            places.settle(&runs, &shown(experiment));
            places.over(&experiment.runs);
        } else {
            *places = Places::default();
        }
        let Some(experiment) = running.filter(|e| e.hides_names()) else {
            // The renders of a blind one must not stay behind another.
            update(&state.agents, Vec::new());
            state.large.take();
            live.set_large(-1);
            return None;
        };
        let run = |id: &String| experiment.runs.iter().find(|r| r.id == *id);
        let order = places.order.iter().filter(|_| !experiment.hides_order());
        let runs: Vec<&Run> = order.filter_map(run).collect();
        let large = state.large.get();
        // Those with a model, over or so far, and of these those with a viewport, which are the slots.
        let has_model = |i: usize| {
            let run = runs[i];
            viewport::is_over(run) || is_at_work(&run) && viewport::shows_so_far(app, run)
        };
        let is_shown = |i: usize| has_model(i) && large.is_none_or(|l| l == i);
        let in_slots: Vec<usize> = (0..runs.len()).filter(|i| is_shown(*i)).collect();
        let agents = runs.iter().enumerate().map(|(i, run)| {
            let slot = in_slots.iter().position(|s| *s == i);
            let so_far = slot.is_some() && is_at_work(run);
            LiveAgent {
                slot: slot.map_or(-1, |slot| slot as i32),
                so_far: if so_far { words::SO_FAR } else { "" }.into(),
                ..agent(app, experiment, i + 1, run, &places.seen)
            }
        });
        update_by(&state.agents, agents.collect(), |a| a.name.clone());
        live.set_large(large.map_or(-1, |i| i as i32));
        let is_building = runs.iter().any(is_at_work);
        let (pause, text) = words::pause(experiment);
        let (pause, text) = if is_building {
            Default::default()
        } else {
            (pause, text)
        };
        live.set_pause(pause.into());
        live.set_pause_text(text.into());
        let counts = Counts::of(experiment);
        live.set_share(counts.share());
        live.set_finished(words::finished(counts).into());
        live.set_left(words::left(experiment).into());
        live.set_note(words::RANK_LATER.into());
        // The next ones are loaded already when the user goes on.
        let ahead = large.map_or(Vec::new(), |at| {
            let count = runs.len();
            let on = (1..count).map(|by| (at + by) % count);
            let back = (1..count).map(|by| (at + count - by) % count);
            let is_there = |i: &usize| has_model(*i);
            let ahead: Vec<_> = [on.clone().find(is_there), back.clone().find(is_there)]
                .into_iter()
                .flatten()
                .collect();
            let is_double = ahead.len() == 2 && ahead[0] == ahead[1];
            ahead[..ahead.len() - usize::from(is_double)].to_vec()
        });
        let these = |all: Vec<usize>| all.into_iter().map(|i| runs[i].clone()).collect();
        Some((large.is_some(), these(in_slots), these(ahead)))
    });
    let Some((large, runs, ahead)) = stand.filter(|_| shows(app)) else {
        return;
    };
    viewport::arrange(app, Arrangement::Live { large });
    if viewport::show(app, runs, ahead) {
        // One that had no model may have it by now.
        viewport::look_again(app);
        load(app);
    }
}

/// Asks for the flat pictures in place of what is not drawn: the page shows no others.
pub fn load(app: &App) {
    app.want(viewport::wants(app));
}

/// What a place shows, without its slot.
fn agent(
    app: &App,
    experiment: &Experiment,
    number: usize,
    run: &Run,
    seen: &HashMap<Build, Seen>,
) -> LiveAgent {
    let is_at_work = is_at_work(&run);
    let is_over = viewport::is_over(run);
    let seen = seen.get(&build(run));
    let mut agent = LiveAgent {
        name: words::agent(number).into(),
        number: number.to_string().into(),
        empty: if is_at_work || is_over {
            words::NO_RENDER
        } else {
            words::state(RunState::Waiting)
        }
        .into(),
        opens: is_at_work || is_over,
        slot: -1,
        ..LiveAgent::default()
    };
    if is_at_work {
        let started = run.outcome.started.unwrap_or(app.now());
        agent.time = words::duration(app.now().saturating_sub(started) as f64).into();
        agent.limit = format!("of {}", words::minutes(experiment.case.minutes)).into();
    }
    let Some(seen) = seen else {
        return agent;
    };
    if is_at_work {
        agent.now = words::blind_step(seen.activity.now).into();
        agent.silence = words::silence(seen.activity.heard, app.now()).into();
    }
    let latest = seen.render.as_ref().map(|(shown, _)| shown.clone());
    let (before, latest) = (seen.before.clone(), latest.unwrap_or_default());
    let (first, second) = if seen.turned {
        (before, latest)
    } else {
        (latest, before)
    };
    (agent.first, agent.first_ground) = (first.image, first.ground);
    (agent.second, agent.second_ground) = (second.image, second.ground);
    agent.turned = seen.turned;
    agent
}

#[cfg(test)]
mod tests {
    use bench::Step;
    use image::RgbaImage;

    use super::*;

    const SIZE: Size = (8, 8);

    fn at_work(ids: &[&str]) -> Vec<Build> {
        ids.iter().map(|id| ((*id).into(), Some(1))).collect()
    }

    fn look(build: &Build) -> Look {
        let activity = Activity {
            now: Step::Blender,
            steps: Vec::new(),
            heard: None,
        };
        let render = pictures::fitted(RgbaImage::new(4, 4), 8, 8);
        (build.clone(), activity, render, None)
    }

    fn at(places: &Places, run: &str) -> usize {
        let mut order = places.order.iter();
        order.position(|r| r == run).expect("it has a place")
    }

    #[test]
    fn a_place_stays_with_its_build() {
        // The places are drawn, so one try proves little.
        for _ in 0..50 {
            let mut places = Places::default();
            places.settle(&["a", "b", "c", "d"], &at_work(&["a", "b"]));
            let before = places.order.clone();
            assert_eq!(before.len(), 4);
            // The next ones start, and others are over.
            places.settle(&["a", "b", "c", "d"], &at_work(&["c", "d"]));
            assert_eq!(places.order, before);
        }
    }

    #[test]
    fn a_place_does_not_follow_the_order_of_the_runs() {
        let first = |_| {
            let mut places = Places::default();
            places.settle(&["a", "b", "c", "d"], &[]);
            at(&places, "a")
        };
        let numbers: HashSet<usize> = (0..200).map(first).collect();
        assert_eq!(numbers.len(), 4);
    }

    #[test]
    fn a_new_build_never_shows_the_render_of_the_one_before() {
        let mut places = Places::default();
        let old = at_work(&["a"]);
        places.settle(&["a"], &old);
        places.answered(vec![look(&old[0])], &old, SIZE);
        // It stays while the build is over and its model is not there yet.
        places.settle(&["a"], &old);
        assert!(places.seen[&old[0]].render.is_some());

        // The same run built again.
        let new = vec![("a".into(), Some(2))];
        places.settle(&["a"], &new);
        assert!(places.seen.is_empty());
        // It was under way when the old one ended.
        places.answered(vec![look(&old[0])], &new, SIZE);
        assert!(places.seen.is_empty());
    }

    #[test]
    fn a_render_is_read_again_only_for_a_larger_place() {
        let mut places = Places::default();
        let one = at_work(&["a"]);
        places.settle(&["a"], &one);
        assert!(places.known(SIZE).is_empty());
        places.answered(vec![look(&one[0])], &one, SIZE);
        assert_eq!(places.known(SIZE).len(), 1);
        assert_eq!(places.known((4, 4)).len(), 1);
        assert!(places.known((9, 8)).is_empty());
    }
}
