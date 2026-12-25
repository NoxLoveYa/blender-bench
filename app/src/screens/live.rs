//! What each agent does now: the page that stands for a blind benchmark while it runs, and the line and the picture of a
//! build in Runs.
//! The page shows what the agents render, so nothing on it may tell whose it is: no version, run, file or word of an
//! agent, no number of a result, and not the order of the runs either.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::hash::{BuildHasher as _, RandomState};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use bench::figures::Counts;
use bench::{Activity, Experiment, Run, State as RunState};
use slint::{ComponentHandle as _, Image, ModelRc, VecModel};

use super::{runs, update, update_by};
use crate::App;
use crate::pictures::{self, Loaded, Shown};
use crate::source::Source;
use crate::ui::{Live, LiveAgent, Screen};
use crate::words;

/// A build at work, by its run and its start: one that is built again is another one.
type Build = (String, Option<u64>);
/// Of a place for a picture, in pixels of the screen.
type Size = (u32, u32);

/// What the looks at a build brought.
struct Seen {
    activity: Activity,
    /// Its latest render, and the size it was made for.
    render: Option<(Shown, Size)>,
    /// The one before, which fades out.
    before: Image,
    /// The latest one lies in the second layer of its viewport.
    turned: bool,
}

/// Where an agent stands. The number is that of the place, not of a run.
struct Place {
    number: usize,
    build: Option<Build>,
}

/// Which build has which place, in this window only.
#[derive(Default)]
struct Places {
    /// By their numbers.
    open: Vec<Place>,
    seen: HashMap<Build, Seen>,
}

/// What a look brought of one build.
type Look = (Build, Activity, Option<Loaded>);

impl Places {
    /// A build that ended leaves its place, with its render. One that is new gets any free place, and keeps it.
    /// `coming`: so many more start soon, and `most` are at work at once. A place without a build for it closes.
    fn settle(&mut self, at_work: &[Build], coming: usize, most: usize) {
        self.seen.retain(|build, _| at_work.contains(build));
        for place in &mut self.open {
            place.build.take_if(|build| !at_work.contains(build));
        }
        let most = most.max(at_work.len());
        let wanted = (at_work.len() + coming).min(most);
        while self.open.len() < wanted {
            let is_new = |n: &usize| self.open.iter().all(|place| place.number != *n);
            let numbers: Vec<_> = (1..=most).filter(is_new).collect();
            let number = numbers[any(numbers.len())];
            let at = self.open.partition_point(|place| place.number < number);
            self.open.insert(
                at,
                Place {
                    number,
                    build: None,
                },
            );
        }
        for build in at_work {
            if self.open.iter().any(|p| p.build.as_ref() == Some(build)) {
                continue;
            }
            let free = self.open.iter_mut().filter(|p| p.build.is_none());
            let mut free: Vec<_> = free.collect();
            let at = any(free.len());
            free[at].build = Some(build.clone());
        }
        while self.open.len() > wanted
            && let Some(at) = self.open.iter().rposition(|p| p.build.is_none())
        {
            self.open.remove(at);
        }
    }

    /// A look may come late: what it says of a build that has ended since is dropped.
    fn answered(&mut self, looks: Vec<Look>, at_work: &[Build], size: Size) {
        for (build, activity, render) in looks {
            if !at_work.contains(&build) {
                continue;
            }
            let seen = self.seen.entry(build).or_insert_with(|| Seen {
                activity: activity.clone(),
                render: None,
                before: Image::default(),
                turned: false,
            });
            seen.activity = activity;
            if let Some(render) = render {
                let before = seen.render.replace((render.into(), size));
                seen.before = before.map(|(shown, _)| shown.image).unwrap_or_default();
                seen.turned = !seen.turned;
            }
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
    /// Of the look that is under way, so that no other one is queued: set when the page it is for was left.
    looking: RefCell<Option<Arc<AtomicBool>>>,
}

impl State {
    /// What the look under way has not begun is of no use any more.
    fn leave(&self) {
        if let Some(left) = self.looking.borrow().as_ref() {
            left.store(true, Ordering::SeqCst);
        }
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
}

/// Another benchmark is open now.
pub fn opened(app: &App) {
    app.live().leave();
    app.live().places.take();
    app.window().global::<Live>().set_at(0.0);
}

fn is_at_work(run: &&Run) -> bool {
    run.outcome.state == RunState::Building
}

fn build(run: &Run) -> Build {
    (run.id.clone(), run.outcome.started)
}

fn at_work(experiment: &Experiment) -> Vec<Build> {
    let runs = experiment.runs.iter();
    runs.filter(is_at_work).map(build).collect()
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
    let Some(experiment) = watched(app) else {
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
    let left = Arc::new(AtomicBool::new(false));
    app.live().looking.replace(Some(left.clone()));
    app.read_live(
        move |source| read(source, &experiment, &known, size, &left),
        move |app, looks| {
            app.live().looking.take();
            if app.data(|d| d.open.as_deref() != Some(&id)) {
                return look(app);
            }
            let at_work = app.data(|d| d.opened().map(at_work).unwrap_or_default());
            let mut places = app.live().places.borrow_mut();
            places.answered(looks, &at_work, size);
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
        Some((build, activity, render))
    };
    runs.filter_map(look).collect()
}

/// How many builds start by themselves as soon as another one ends.
fn coming(experiment: &Experiment) -> usize {
    let outcomes = || experiment.runs.iter().map(|r| &r.outcome);
    if outcomes().any(words::waits_for_place) || !words::halted(experiment).is_empty() {
        return 0;
    }
    let waiting = |o: &&bench::Outcome| o.state == RunState::Waiting && !o.lost;
    outcomes().filter(waiting).count()
}

pub fn draw(app: &App) {
    let window = app.window();
    let live = window.global::<Live>();
    let state = app.live();
    app.data(|data| {
        let mut places = state.places.borrow_mut();
        let running = data.opened().filter(|e| data.is_running(&e.id));
        if let Some(experiment) = running {
            let most = experiment.runs.len().min(experiment.parallel as usize);
            places.settle(&at_work(experiment), coming(experiment), most);
        } else {
            *places = Places::default();
        }
        let Some(experiment) = running.filter(|e| e.hides_names()) else {
            // The renders of a blind one must not stay behind another.
            update(&state.agents, Vec::new());
            return;
        };
        let agent = |place: &Place| agent(app, experiment, place, &places.seen);
        let open = places.open.iter().filter(|_| !experiment.hides_order());
        update_by(&state.agents, open.map(agent).collect(), |a| a.name.clone());
        let (pause, text) = words::pause(experiment);
        live.set_pause(pause.into());
        live.set_pause_text(text.into());
        let counts = Counts::of(experiment);
        live.set_share(counts.share());
        live.set_finished(words::finished(counts).into());
        live.set_left(words::left(experiment).into());
        live.set_note(words::RANK_LATER.into());
    });
}

fn agent(
    app: &App,
    experiment: &Experiment,
    place: &Place,
    seen: &HashMap<Build, Seen>,
) -> LiveAgent {
    let name = words::agent(place.number).into();
    let Some(build) = &place.build else {
        return LiveAgent {
            name,
            empty: words::NEXT_BUILD.into(),
            ..LiveAgent::default()
        };
    };
    let started = build.1.unwrap_or(app.now());
    let agent = LiveAgent {
        name,
        empty: words::NO_RENDER.into(),
        time: words::duration(app.now().saturating_sub(started) as f64).into(),
        limit: format!("of {}", words::minutes(experiment.case.minutes)).into(),
        ..LiveAgent::default()
    };
    let Some(seen) = seen.get(build) else {
        return agent;
    };
    let latest = seen.render.as_ref().map(|(shown, _)| shown.image.clone());
    let layers = (seen.before.clone(), latest.unwrap_or_default());
    let (first, second) = if seen.turned {
        layers
    } else {
        (layers.1, layers.0)
    };
    LiveAgent {
        now: words::blind_step(seen.activity.now).into(),
        silence: words::silence(seen.activity.heard, app.now()).into(),
        first,
        second,
        turned: seen.turned,
        ..agent
    }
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
        (build.clone(), activity, render)
    }

    fn number(places: &Places, build: &Build) -> usize {
        let mut open = places.open.iter();
        let place = open.find(|p| p.build.as_ref() == Some(build));
        place.expect("it has a place").number
    }

    #[test]
    fn a_place_stays_with_its_build_while_others_end() {
        // The places are drawn, so one try proves little.
        for _ in 0..50 {
            let mut places = Places::default();
            let four = at_work(&["a", "b", "c", "d"]);
            places.settle(&four[..2], 6, 4);
            let first = [0, 1].map(|i| number(&places, &four[i]));
            assert_eq!(places.open.len(), 4);
            places.settle(&four, 4, 4);
            assert_eq!([0, 1].map(|i| number(&places, &four[i])), first);

            let kept = number(&places, &four[3]);
            let next = at_work(&["d", "e"]);
            places.settle(&next, 1, 4);
            assert_eq!(number(&places, &next[0]), kept);
            assert_eq!(places.open.len(), 3);
            places.settle(&next[..1], 0, 4);
            assert_eq!(number(&places, &next[0]), kept);
            assert_eq!(places.open.len(), 1);
        }
    }

    #[test]
    fn a_place_does_not_follow_the_order_of_the_runs() {
        let four = at_work(&["a", "b", "c", "d"]);
        let first = |_| {
            let mut places = Places::default();
            places.settle(&four, 0, 4);
            number(&places, &four[0])
        };
        let numbers: HashSet<usize> = (0..200).map(first).collect();
        assert_eq!(numbers.len(), 4);
    }

    #[test]
    fn a_new_build_never_shows_the_render_of_the_one_before() {
        let mut places = Places::default();
        let old = at_work(&["a"]);
        places.settle(&old, 1, 1);
        places.answered(vec![look(&old[0])], &old, SIZE);
        assert!(places.seen[&old[0]].render.is_some());

        // The next run, and the same one built again.
        for new in [at_work(&["b"]), vec![("a".into(), Some(2))]] {
            places.settle(&new, 0, 1);
            assert_eq!(number(&places, &new[0]), 1);
            assert!(places.seen.is_empty());
            // It was under way when the old one ended.
            places.answered(vec![look(&old[0])], &new, SIZE);
            assert!(places.seen.is_empty());
        }
    }

    #[test]
    fn a_render_is_read_again_only_for_a_larger_place() {
        let mut places = Places::default();
        let one = at_work(&["a"]);
        places.settle(&one, 0, 1);
        assert!(places.known(SIZE).is_empty());
        places.answered(vec![look(&one[0])], &one, SIZE);
        assert_eq!(places.known(SIZE).len(), 1);
        assert_eq!(places.known((4, 4)).len(), 1);
        assert!(places.known((9, 8)).is_empty());
    }
}
