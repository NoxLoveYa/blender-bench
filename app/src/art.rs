//! Things of boxes drawn with the processor: the icon of the app, and the pictures of the demo. The camera is that of
//! the real pictures: the front is towards -Y, yaw 0 looks at it, 90 at the model's left (+X).

use image::{Rgba, RgbaImage};

type V3 = [f32; 3];

/// How one crate or stool differs from the next.
#[derive(Clone, Copy)]
pub struct Look {
    pub wood: V3,
    /// Of a crate: boards on each side.
    pub boards: u32,
    /// Of a crate: 0 none, 1 a diagonal, 2 a cross.
    pub braces: u32,
    pub height: f32,
    /// How wide the frame, or a leg, is.
    pub frame: f32,
    pub metal: bool,
}

/// An oriented box: its middle, half its size, and the two directions it is turned to.
struct Block {
    middle: V3,
    half: V3,
    axes: [V3; 3],
    colour: V3,
    /// Drawn after those with a lower one.
    order: f32,
}

fn dot(a: V3, b: V3) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: V3, b: V3) -> V3 {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn along(p: V3, axis: V3, by: f32) -> V3 {
    [0, 1, 2].map(|i| p[i] + axis[i] * by)
}

struct Camera {
    right: V3,
    up: V3,
    /// Towards the camera.
    back: V3,
}

impl Camera {
    fn new(yaw: f32, pitch: f32) -> Self {
        let ((sy, cy), (sp, cp)) = (yaw.to_radians().sin_cos(), pitch.to_radians().sin_cos());
        let right = [cy, sy, 0.0];
        let back = [sy * cp, -cy * cp, sp];
        Self {
            right,
            up: cross(back, right),
            back,
        }
    }
}

/// Twice as large as the picture, for smooth edges. Colours are multiplied with their alpha.
struct Canvas {
    side: usize,
    pixels: Vec<[f32; 4]>,
}

impl Canvas {
    /// Fills a convex shape. `top` and `low` shade it from its highest to its lowest line.
    fn fill(&mut self, points: &[[f32; 2]], colour: V3, alpha: f32) {
        let ys = points.iter().map(|p| p[1]);
        let (top, end) = ys.fold((f32::MAX, f32::MIN), |(a, b), y| (a.min(y), b.max(y)));
        let first = (top - 0.5).ceil().max(0.0) as usize;
        let last = ((end - 0.5).ceil().max(0.0) as usize).min(self.side);
        for row in first..last {
            let y = row as f32 + 0.5;
            let (mut from, mut to) = (f32::MAX, f32::MIN);
            for (i, a) in points.iter().enumerate() {
                let b = points[(i + 1) % points.len()];
                if (a[1] <= y) != (b[1] <= y) {
                    let x = a[0] + (y - a[1]) / (b[1] - a[1]) * (b[0] - a[0]);
                    (from, to) = (from.min(x), to.max(x));
                }
            }
            let begin = (from - 0.5).ceil().max(0.0) as usize;
            let stop = ((to - 0.5).ceil().max(0.0) as usize).min(self.side);
            if begin >= stop {
                continue;
            }
            // A little darker towards the floor.
            let shade = 1.0 - 0.14 * y / self.side as f32;
            let [r, g, b] = colour.map(|c| c * shade * alpha);
            for pixel in &mut self.pixels[row * self.side + begin..row * self.side + stop] {
                let keep = 1.0 - alpha;
                *pixel = [
                    r + pixel[0] * keep,
                    g + pixel[1] * keep,
                    b + pixel[2] * keep,
                    alpha + pixel[3] * keep,
                ];
            }
        }
    }

    fn picture(&self) -> RgbaImage {
        let side = self.side as u32 / 2;
        RgbaImage::from_fn(side, side, |x, y| {
            let at = |dx: usize, dy: usize| {
                self.pixels[(y as usize * 2 + dy) * self.side + x as usize * 2 + dx]
            };
            let four = [at(0, 0), at(1, 0), at(0, 1), at(1, 1)];
            let [r, g, b, a] = [0, 1, 2, 3].map(|c| four.iter().map(|p| p[c]).sum::<f32>() / 4.0);
            let plain = |c: f32| (c / a.max(0.001) * 255.0).clamp(0.0, 255.0) as u8;
            Rgba([plain(r), plain(g), plain(b), (a * 255.0) as u8])
        })
    }
}

const STRAIGHT: [V3; 3] = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];

/// Boards and a frame on every side of a dark core.
fn crate_blocks(look: Look, camera: &Camera) -> Vec<Block> {
    let Look {
        wood,
        height,
        frame,
        ..
    } = look;
    let dark = wood.map(|c| c * 0.45);
    let frame_wood = wood.map(|c| c * 1.12);
    let mut blocks = vec![Block {
        middle: [0.0, 0.0, height],
        half: [0.93, 0.93, height - 0.05],
        axes: STRAIGHT,
        colour: dark,
        order: 0.0,
    }];
    // The four sides, then the lid: outwards, sideways, up, and half the height of the side.
    let side = |yaw: f32| {
        let (s, c) = yaw.to_radians().sin_cos();
        ([s, -c, 0.0], [c, s, 0.0], [0.0, 0.0, 1.0], height)
    };
    let lid = ([0.0, 0.0, 1.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], 1.0);
    let sides = [side(0.0), side(90.0), side(180.0), side(270.0), lid];
    for (out, across, up, tall) in sides {
        let facing = dot(out, camera.back);
        if facing <= 0.0 {
            continue;
        }
        let is_lid = out[2] > 0.5;
        let from = if is_lid { [0.0, 0.0, height] } else { [0.0; 3] };
        let reach = if is_lid { height } else { 1.0 };
        let centre = if is_lid { from } else { [0.0, 0.0, height] };
        let mut put = |x: f32, y: f32, z: f32, half: V3, turn: f32, colour: V3, layer: f32| {
            let (s, c) = turn.sin_cos();
            let a = [0, 1, 2].map(|i| across[i] * c + up[i] * s);
            let b = [0, 1, 2].map(|i| up[i] * c - across[i] * s);
            blocks.push(Block {
                middle: along(along(along(centre, across, x), up, y), out, z),
                half,
                axes: [a, b, out],
                colour,
                order: 1.0 + facing * 10.0 + layer,
            });
        };
        let step = 2.0 * tall / look.boards as f32;
        for i in 0..look.boards {
            let tint = 0.9 + 0.13 * ((i * 7 + 3) % 5) as f32 / 4.0;
            let y = -tall + (i as f32 + 0.5) * step;
            put(
                0.0,
                y,
                reach - 0.05,
                [0.97, step * 0.47, 0.03],
                0.0,
                wood.map(|c| c * tint),
                0.0,
            );
        }
        let length = (1.0 - frame).hypot(tall - frame);
        let lean = (tall - frame).atan2(1.0 - frame);
        for i in 0..look.braces {
            let turn = if i == 0 { lean } else { -lean };
            put(
                0.0,
                0.0,
                reach,
                [length, frame * 0.8, 0.03],
                turn,
                wood.map(|c| c * 1.04),
                0.1 + i as f32 * 0.1,
            );
        }
        for end in [-1.0, 1.0] {
            put(
                0.0,
                end * (tall - frame),
                reach + 0.01,
                [1.0, frame, 0.05],
                0.0,
                frame_wood,
                0.3,
            );
            put(
                end * (1.0 - frame),
                0.0,
                reach + 0.02,
                [frame, tall, 0.05],
                0.0,
                frame_wood,
                0.4,
            );
        }
        if look.metal {
            for (x, y) in [(-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
                let size = frame * 1.25;
                let place = (x * (1.0 - size), y * (tall - size));
                put(
                    place.0,
                    place.1,
                    reach + 0.05,
                    [size, size, 0.035],
                    0.0,
                    [0.42, 0.43, 0.46],
                    0.5,
                );
            }
        }
    }
    blocks
}

fn stool_blocks(look: Look, camera: &Camera) -> Vec<Block> {
    let Look {
        wood,
        height,
        frame,
        ..
    } = look;
    let mut blocks = Vec::new();
    let mut put = |middle: V3, half: V3, tint: f32, order: f32| {
        blocks.push(Block {
            middle,
            half,
            axes: STRAIGHT,
            colour: wood.map(|c| c * tint),
            order,
        });
    };
    let top = height * 1.7;
    for (x, y) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
        let leg = [x * 0.72, y * 0.72, top / 2.0];
        put(leg, [frame, frame, top / 2.0], 0.92, dot(leg, camera.back));
        // From this leg to the next one round.
        let rail = if x == y {
            [0.0, y * 0.72, top * 0.35]
        } else {
            [x * 0.72, 0.0, top * 0.35]
        };
        let half = if x == y {
            [0.72, frame * 0.6, frame * 0.7]
        } else {
            [frame * 0.6, 0.72, frame * 0.7]
        };
        put(rail, half, 0.8, dot(rail, camera.back));
    }
    let boards = look.boards.clamp(2, 5);
    for i in 0..boards {
        let step = 1.9 / boards as f32;
        let y = -0.95 + (i as f32 + 0.5) * step;
        let tint = 1.0 + 0.1 * (i % 2) as f32;
        put(
            [0.0, y, top + 0.08],
            [0.97, step * 0.485, 0.09],
            tint,
            10.0 + y * camera.back[1],
        );
    }
    blocks
}

/// What is drawn.
#[derive(Clone, Copy, PartialEq)]
pub enum Thing {
    Crate,
    Stool,
}

/// `side` pixels square, on this colour or on nothing.
pub fn draw(
    thing: Thing,
    look: Look,
    yaw: f32,
    pitch: f32,
    side: u32,
    ground: Option<V3>,
) -> RgbaImage {
    let camera = Camera::new(yaw, pitch);
    let mut blocks = match thing {
        Thing::Crate => crate_blocks(look, &camera),
        Thing::Stool => stool_blocks(look, &camera),
    };
    blocks.sort_by(|a, b| a.order.total_cmp(&b.order));

    let side = side.max(8) as usize * 2;
    let mut canvas = Canvas {
        side,
        pixels: vec![ground.map_or([0.0; 4], |[r, g, b]| [r, g, b, 1.0]); side * side],
    };
    let middle = [
        0.0,
        0.0,
        if thing == Thing::Crate {
            look.height
        } else {
            look.height * 0.95
        },
    ];
    let zoom = side as f32 * 0.255;
    let place = |p: V3| {
        let p = along(p, middle, -1.0);
        [
            side as f32 / 2.0 + dot(p, camera.right) * zoom,
            side as f32 / 2.0 - dot(p, camera.up) * zoom,
        ]
    };
    // Over the left shoulder of the camera.
    let light =
        [0, 1, 2].map(|i| camera.back[i] * 0.5 + camera.up[i] * 0.72 - camera.right[i] * 0.48);
    for block in &blocks {
        for (i, axis) in block.axes.iter().enumerate() {
            for sign in [-1.0, 1.0] {
                let normal = axis.map(|c| c * sign);
                if dot(normal, camera.back) <= 0.0 {
                    continue;
                }
                let (a, b) = ((i + 1) % 3, (i + 2) % 3);
                let face = along(block.middle, normal, block.half[i]);
                let corners = [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)].map(|(u, v)| {
                    let edge = along(face, block.axes[a], u * block.half[a]);
                    place(along(edge, block.axes[b], v * block.half[b]))
                });
                let lit = 0.36 + 0.72 * dot(normal, light).max(0.0);
                canvas.fill(&corners, block.colour.map(|c| (c * lit).min(1.0)), 1.0);
            }
        }
    }
    canvas.picture()
}

/// The icon of the app: a plain crate, cut close.
pub fn icon(side: u32) -> RgbaImage {
    let look = Look {
        wood: [0.86, 0.62, 0.38],
        boards: 1,
        braces: 1,
        height: 1.0,
        frame: 0.17,
        metal: false,
    };
    let large = draw(Thing::Crate, look, 38.0, 28.0, side * 5 / 3, None);
    let edge = (large.width() - side) / 2;
    image::imageops::crop_imm(&large, edge, edge, side, side).to_image()
}
