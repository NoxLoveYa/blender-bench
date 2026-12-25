//! The camera that all pictures of a screen share: at an angle of the case, or somewhere on the turn around the model.

use std::collections::HashMap;
use std::path::PathBuf;

use bench::{Experiment, Run, View};

use super::shot;
use crate::App;
use crate::pictures::{Shown, Want};
use crate::words;

/// Around the model in steps of 10 degrees, from its front.
pub const FRAMES: i32 = 36;
/// How far above the horizon the camera of the turntable is.
const PITCH: f32 = 10.0;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Camera {
    /// The angle of the case that is shown; `None` while it is turned.
    pub view: Option<usize>,
    pub frame: i32,
}

/// The reference picture beside the results.
pub struct Reference {
    pub path: PathBuf,
    /// "Front", or "Nearest picture: front".
    pub line: String,
}

impl Camera {
    /// The first angle of the case.
    pub fn first(views: &[View]) -> Self {
        views.first().map_or(Self::default(), |v| Self {
            view: Some(0),
            frame: nearest_frame(v.yaw),
        })
    }

    pub fn turned(frame: i32) -> Self {
        Self {
            view: None,
            frame: frame.rem_euclid(FRAMES),
        }
    }

    pub fn at_angle(views: &[View], view: usize) -> Option<Self> {
        views.get(view).map(|v| Self {
            view: Some(view),
            frame: nearest_frame(v.yaw),
        })
    }

    /// Of the flat pictures the one taken from nearest to a camera anywhere: an angle of the case, or a step of the
    /// turn.
    pub fn nearest_to(views: &[View], yaw: f32, pitch: f32) -> Self {
        let here = towards(yaw, pitch);
        let near = |camera: Self| {
            let (yaw, pitch) = camera.place(views);
            dot(towards(yaw, pitch), here)
        };
        let mut best = Self::turned(nearest_frame(yaw));
        // Of equal ones the angle of the case.
        let mut nearness = near(best) - 1e-4;
        for angle in (0..views.len()).filter_map(|i| Self::at_angle(views, i)) {
            if near(angle) > nearness {
                (best, nearness) = (angle, near(angle));
            }
        }
        best
    }

    /// Around the model and above the horizon.
    fn place(self, views: &[View]) -> (f32, f32) {
        let view = self.view.and_then(|i| views.get(i));
        view.map_or((self.frame as f32 * 10.0, PITCH), |v| (v.yaw, v.pitch))
    }

    pub fn degrees(self, views: &[View]) -> String {
        format!("{:.0}\u{b0}", self.place(views).0.rem_euclid(360.0))
    }

    /// The reference picture taken from nearest to the camera, and whether it is the very same angle.
    fn nearest(self, views: &[View]) -> Option<(usize, bool)> {
        if let Some(view) = self
            .view
            .filter(|i| views.get(*i).is_some_and(|v| v.reference.is_some()))
        {
            return Some((view, true));
        }
        let (yaw, pitch) = self.place(views);
        let here = towards(yaw, pitch);
        let near = |v: &View| dot(towards(v.yaw, v.pitch), here);
        let with_picture = views
            .iter()
            .enumerate()
            .filter(|(_, v)| v.reference.is_some());
        with_picture
            .max_by(|a, b| near(a.1).total_cmp(&near(b.1)))
            .map(|(i, _)| (i, false))
    }

    pub fn reference(self, experiment: &Experiment) -> Option<Reference> {
        let views = &experiment.case.views;
        let (i, exact) = self.nearest(views)?;
        let angle = words::angle(&views[i]);
        Some(Reference {
            path: experiment.case_dir.join(views[i].reference.as_ref()?),
            line: if exact {
                angle
            } else {
                format!("Nearest picture: {}", angle.to_lowercase())
            },
        })
    }

    /// What this run shows now.
    pub fn picture(self, views: &[View], run: &Run) -> PathBuf {
        let view = self.view.and_then(|i| views.get(i));
        view.map_or_else(|| turned(run, self.frame), |v| shot(run, &v.name))
    }

    /// Of these runs what the next `steps` of a turn show, from here outwards to both sides.
    pub fn around(self, runs: &[&Run], steps: i32) -> Vec<PathBuf> {
        let mut paths = Vec::new();
        for step in 0..=steps.min(FRAMES / 2) {
            paths.extend(runs.iter().map(|run| turned(run, self.frame + step)));
            paths.extend(runs.iter().map(|run| turned(run, self.frame - step)));
        }
        paths
    }
}

/// From the model to a camera there.
fn towards(yaw: f32, pitch: f32) -> [f32; 3] {
    let ((sy, cy), (sp, cp)) = (yaw.to_radians().sin_cos(), pitch.to_radians().sin_cos());
    [sy * cp, cy * cp, sp]
}

fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a.iter().zip(b).map(|(a, b)| a * b).sum()
}

fn nearest_frame(yaw: f32) -> i32 {
    ((yaw / 10.0).round() as i32).rem_euclid(FRAMES)
}

fn turned(run: &Run, frame: i32) -> PathBuf {
    run.dir
        .join("shots")
        .join("turn")
        .join(format!("{:02}.png", frame.rem_euclid(FRAMES)))
}

/// The last picture of each place, by a name for it: it stays until the next one is there.
#[derive(Default)]
pub struct Held(HashMap<String, Shown>);

impl Held {
    pub fn show(&mut self, app: &App, place: &str, want: &Want) -> Shown {
        if let Some(there) = app.picture(want) {
            self.0.insert(place.to_owned(), there);
        }
        self.0.get(place).cloned().unwrap_or_default()
    }

    /// Forgets the places that are not shown any more.
    pub fn keep(&mut self, is_shown: impl Fn(&str) -> bool) {
        self.0.retain(|place, _| is_shown(place));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn view(yaw: f32, pitch: f32, has_reference: bool) -> View {
        View {
            name: "v".into(),
            yaw,
            pitch,
            reference: has_reference.then(PathBuf::new),
        }
    }

    #[test]
    fn the_reference_is_the_one_from_nearest_to_the_camera() {
        let views = [
            view(0.0, 5.0, true),
            view(90.0, 5.0, true),
            view(180.0, 5.0, false),
            view(0.0, 80.0, true),
        ];
        let at = |view, frame| Camera { view, frame }.nearest(&views);
        assert_eq!(at(Some(1), 0), Some((1, true)));
        assert_eq!(at(None, 35), Some((0, false)));
        assert_eq!(at(None, 11), Some((1, false)));
        // From the back only a picture from the side or the top is left.
        assert_ne!(at(Some(2), 18), Some((0, false)));
        assert_eq!(Camera::default().nearest(&views[2..3]), None);
        assert_eq!((nearest_frame(357.0), nearest_frame(-10.0)), (0, 35));
        let flat = |yaw, pitch| Camera::nearest_to(&views, yaw, pitch);
        assert_eq!(flat(2.0, 3.0).view, Some(0));
        assert_eq!(flat(47.0, 12.0), Camera::turned(5));
        assert_eq!(flat(200.0, 80.0).view, Some(3));
    }
}
