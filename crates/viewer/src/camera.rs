//! Where the model is looked at from, framed as `blender/photograph.py` does.

use glam::Vec3;

use crate::outline::Outline;

/// The pitch of the turntable pictures. Always counted in the framing.
pub const TURN_PITCH: f32 = 10.0;
const MARGIN: f32 = 1.08;
/// The same for a viewport that is filled.
const FILLED: f32 = 1.07;
const ZOOM: (f32, f32) = (0.5, 32.0);
/// How far a pan or a zoom may take the camera past the middle of the model, in widths of the picture.
const FARTHEST: f32 = 0.6;
/// How far it may look past it at all. A turn can bring a shift that was made at `FARTHEST` beyond that.
const LOST: f32 = 8.0;
/// Degrees for one pixel of a drag.
const TURN: f32 = 0.4;

/// The state of a camera, without the size of the model: the same state shows every model equally large.
///
/// It is orthographic, as the flat pictures are.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Camera {
    /// Degrees around the model: 0 looks at the front (-Y in Blender), 90 at its left (+X).
    pub yaw: f32,
    /// Degrees above the horizon, from -90 to 90.
    pub pitch: f32,
    /// 1 shows what the flat pictures show.
    pub zoom: f32,
    /// What it turns around: from the middle of the model, in Blender's axes and widths of the picture at zoom 1.
    pub target: [f32; 3],
}

impl Default for Camera {
    fn default() -> Self {
        Self::at(0.0, TURN_PITCH)
    }
}

impl Camera {
    /// As the flat picture of this angle.
    pub fn at(yaw: f32, pitch: f32) -> Self {
        Self {
            yaw,
            pitch,
            zoom: 1.0,
            target: [0.0; 3],
        }
        .sane()
    }

    /// Turns and tilts by a drag of so many pixels; the side that is grabbed follows the pointer. The middle of the model
    /// stays where it is in the viewport.
    pub fn turn(&mut self, dx: f32, dy: f32) {
        let middle = self.middle((1, 1));
        self.yaw -= dx * TURN;
        self.pitch += dy * TURN;
        *self = self.sane().with_middle(middle);
    }

    /// The same camera with the middle of the model this far right of and below the middle of the viewport, in shorter
    /// sides of it: what `middle` gives for a viewport of one pixel.
    pub fn with_middle(self, (x, y): (f32, f32)) -> Self {
        let mut camera = self.sane();
        let (right, up, _) = camera.axes();
        camera.target = ((up * y - right * x) / camera.zoom).into();
        camera.sane()
    }

    /// Moves the model with the pointer, by a drag of so many pixels in a viewport of this size.
    pub fn pan(&mut self, dx: f32, dy: f32, viewport: (u32, u32)) {
        let (right, up, _) = self.axes();
        let step = (right * dx - up * dy) / self.pixels(viewport);
        let was = Vec3::from(self.target);
        self.target = (was - step).into();
        self.held(was);
    }

    /// Zooms by a factor (over 1: closer). What is under the pointer, at `x`, `y` in the viewport, stays there.
    pub fn zoom(&mut self, factor: f32, x: f32, y: f32, viewport: (u32, u32)) {
        let (right, up, _) = self.axes();
        let from_middle =
            right * (x - viewport.0 as f32 / 2.0) - up * (y - viewport.1 as f32 / 2.0);
        let before = from_middle / self.pixels(viewport);
        self.zoom *= factor;
        *self = self.sane();
        let after = from_middle / self.pixels(viewport);
        let was = Vec3::from(self.target);
        self.target = (was + before - after).into();
        self.held(was);
    }

    /// No further past the middle of the model than `FARTHEST`, or than it was.
    fn held(&mut self, was: Vec3) {
        let most = was.length().max(FARTHEST);
        self.target = Vec3::from(self.target).clamp_length_max(most).into();
        *self = self.sane();
    }

    /// From this angle, with the middle of the model (as `View::pitches` frame it) in the middle of the viewport and so
    /// large that it just fits, also when it is turned around at this pitch. The middle is that at every angle.
    pub fn filling(
        model: &Outline,
        pitches: &[f32],
        (yaw, pitch): (f32, f32),
        viewport: (u32, u32),
    ) -> Self {
        let (across, above, below) = model.extent(pitch);
        let (width, height) = (viewport.0.max(1) as f32, viewport.1.max(1) as f32);
        // As much room above the middle as below it: what reaches further takes it on both sides.
        let pixels = (width / across).min(height / (2.0 * above.max(below))) / FILLED;
        let zoom = pixels * framing(model.size, pitches) / width.min(height);
        let camera = Self::at(yaw, pitch);
        if !zoom.is_finite() {
            return camera;
        }
        Self { zoom, ..camera }.sane()
    }

    /// The width that the flat pictures show of a model of this size.
    pub fn framed(size: [f32; 3], pitches: &[f32]) -> f32 {
        framing(Vec3::from(size), pitches)
    }

    /// Where the middle of the model is, in pixels right of and below the middle of the viewport.
    pub fn middle(&self, viewport: (u32, u32)) -> (f32, f32) {
        let (right, up, _) = self.axes();
        let target = Vec3::from(self.target) * self.pixels(viewport);
        (-right.dot(target), up.dot(target))
    }

    /// Within its limits, whatever was put into it.
    pub(crate) fn sane(self) -> Self {
        let or = |value: f32, other: f32| if value.is_finite() { value } else { other };
        let target = Vec3::from(self.target.map(|v| or(v, 0.0)));
        Self {
            yaw: or(self.yaw, 0.0).rem_euclid(360.0),
            pitch: or(self.pitch, TURN_PITCH).clamp(-90.0, 90.0),
            zoom: or(self.zoom, 1.0).clamp(ZOOM.0, ZOOM.1),
            target: target.clamp_length_max(LOST).into(),
        }
    }

    /// Right and up in the picture, and towards the camera.
    pub(crate) fn axes(&self) -> (Vec3, Vec3, Vec3) {
        let right = Vec3::new(
            self.yaw.to_radians().cos(),
            self.yaw.to_radians().sin(),
            0.0,
        );
        let away = direction(self.yaw, self.pitch);
        (right, away.cross(right), away)
    }

    /// How many pixels one width of the picture takes. It fits into the shorter side of the viewport.
    pub fn pixels(&self, viewport: (u32, u32)) -> f32 {
        viewport.0.min(viewport.1).max(1) as f32 * self.zoom
    }
}

/// From the model towards a camera or lamp at this angle.
pub(crate) fn direction(yaw: f32, pitch: f32) -> Vec3 {
    let (yaw, pitch) = (yaw.to_radians(), pitch.to_radians());
    Vec3::new(
        yaw.sin() * pitch.cos(),
        -yaw.cos() * pitch.cos(),
        pitch.sin(),
    )
}

/// `framing` of `photograph.py`: the width of the picture for a model of this size, the same for all angles.
pub(crate) fn framing(size: Vec3, pitches: &[f32]) -> f32 {
    let across = size.x.hypot(size.y);
    pitches
        .iter()
        .chain([&TURN_PITCH])
        .filter(|pitch| pitch.is_finite())
        .map(|pitch| pitch.to_radians())
        .map(|pitch| size.z * pitch.cos().abs() + across * pitch.sin().abs())
        .fold(across, f32::max)
        * MARGIN
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The numbers are what `framing` of `photograph.py` gives.
    #[test]
    fn a_model_is_framed_as_in_the_flat_pictures() {
        let close = |a: f32, b: f32| assert!((a - b).abs() < 1e-4, "{a} is not {b}");
        close(
            framing(Vec3::new(0.321, 0.248, 0.305), &[0.0, 90.0, 25.0]),
            0.483_68,
        );
        close(framing(Vec3::new(1.0, 1.0, 5.0), &[]), 5.583_18);
        close(framing(Vec3::new(4.0, 3.0, 0.1), &[0.0]), 5.4);

        let (right, up, away) = Camera::at(0.0, 0.0).axes();
        assert!(right.abs_diff_eq(Vec3::X, 1e-6) && up.abs_diff_eq(Vec3::Z, 1e-6));
        assert!(away.abs_diff_eq(Vec3::NEG_Y, 1e-6));
        let (right, up, _) = Camera::at(90.0, 90.0).axes();
        assert!(right.abs_diff_eq(Vec3::Y, 1e-6) && up.abs_diff_eq(Vec3::NEG_X, 1e-6));
    }

    #[test]
    fn a_filled_viewport_holds_the_whole_model_and_the_middle_moves_with_a_pan() {
        let close = |a: f32, b: f32| assert!((a - b).abs() < 1e-3, "{a} is not {b}");
        // A flat, wide thing in a wide viewport: as wide as that, less the margin.
        let (size, viewport) = ([4.0, 3.0, 0.1], (900, 300));
        let flat = Outline::of_box(size);
        let camera = Camera::filling(&flat, &[0.0], (0.0, 0.0), viewport);
        let across = camera.pixels(viewport) * 5.0 / framing(Vec3::from(size), &[0.0]);
        close(across, 900.0 / FILLED);
        // From above the height is what counts.
        assert!(Camera::filling(&flat, &[0.0, 90.0], (0.0, 90.0), viewport).zoom < camera.zoom);
        let nothing = Outline::of_box([0.0; 3]);
        assert!(Camera::filling(&nothing, &[], (0.0, 0.0), viewport) == Camera::at(0.0, 0.0));

        let mut moved = camera;
        close(moved.middle(viewport).0, 0.0);
        moved.pan(30.0, -12.0, viewport);
        let (x, y) = moved.middle(viewport);
        close(x, 30.0);
        close(y, -12.0);
    }

    /// Also one that is zoomed far in at an edge, and over the top or from below.
    #[test]
    fn a_turn_leaves_the_middle_of_the_model_where_it_is() {
        let close = |a: f32, b: f32| assert!((a - b).abs() < 1e-2, "{a} is not {b}");
        let viewport = (900, 300);
        let mut camera = Camera::at(35.0, 25.0);
        camera.zoom(8.0, 800.0, 40.0, viewport);
        camera.pan(200.0, 100.0, viewport);
        let (x, y) = camera.middle(viewport);
        assert!(x.abs() > 100.0 && y.abs() > 100.0, "{x} {y}");
        for (dx, dy) in [(90.0, 0.0), (0.0, 100.0), (-300.0, -400.0), (41.0, 7.0)] {
            camera.turn(dx, dy);
            let now = camera.middle(viewport);
            close(now.0, x);
            close(now.1, y);
        }
        // As filled, at every pitch: also a cone, whose foot reaches further down than its tip reaches up. All of it
        // is in the picture.
        let ring = (0..36).map(|i| {
            let (y, x) = (i as f32 * 10.0).to_radians().sin_cos();
            Vec3::new(x, y, -1.0)
        });
        let cone = Outline::of(&ring.chain([Vec3::Z]).collect::<Vec<_>>());
        for pitch in [-90.0, -45.0, 0.0, 45.0, 90.0] {
            let filled = Camera::filling(&cone, &[0.0], (10.0, pitch), viewport);
            assert_eq!(filled.middle(viewport), (0.0, 0.0), "{pitch}");
            let (_, above, below) = cone.extent(pitch);
            let high = 2.0 * above.max(below) / framing(cone.size, &[0.0]);
            assert!(filled.pixels(viewport) * high <= 300.0, "{pitch}");
        }
    }
}
