//! Draws how one version of a model turns into the next, without a window:
//! `cargo run --release -p viewer --example morph -- [--size=960x720] <folder> <a.glb> <b.glb> [<c.glb> ...]`
//!
//! `sheet.png` holds ten moments of it and `frames` every picture, 60 for a second. Each further model is asked for
//! while the one before it still turns. With `--time` it measures instead, and draws nothing.

use std::error::Error;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver};
use std::thread;
use std::time::{Duration, Instant};

use image::RgbaImage;
use image::imageops::{self, FilterType};
use viewer::{Camera, Drawn, Event, MORPH, Outline, View, Viewer};

type Failure = Box<dyn Error>;

const PITCHES: [f32; 3] = [0.0, 90.0, 25.0];
const ANGLE: (f32, f32) = (35.0, 20.0);
const LARGE: (u32, u32) = (960, 720);
const TILE: (u32, u32) = (400, 260);
/// Of a picture in the sheet.
const WIDTH: u32 = 480;
/// Without a picture for so long, nothing changes any more.
const PATIENCE: Duration = Duration::from_secs(3);
const FRAME: Duration = Duration::from_micros(16_667);

struct Stage {
    viewer: Viewer,
    events: Receiver<(Instant, Event)>,
}

impl Stage {
    fn new() -> Self {
        let (tell, events) = mpsc::channel();
        let viewer = Viewer::start(move |event| {
            let _ = tell.send((Instant::now(), event));
        });
        Self { viewer, events }
    }

    /// The next picture, or None when nothing came for so long.
    fn next(&self, patience: Duration) -> Result<Option<(Instant, Drawn)>, Failure> {
        match self.events.recv_timeout(patience) {
            Ok((at, Event::Drawn(drawn))) => Ok(Some((at, drawn))),
            Ok((_, Event::Failed { model, error })) => {
                Err(format!("{}: {error} ({})", model.display(), error.detail()).into())
            }
            Ok((_, Event::Lost(error))) => Err(format!("{error} ({})", error.detail()).into()),
            Err(_) => Ok(None),
        }
    }

    /// All pictures until nothing comes any more.
    fn rest(&self) -> Result<Vec<(Instant, Drawn)>, Failure> {
        let mut found = Vec::new();
        while let Some(drawn) = self.next(PATIENCE)? {
            found.push(drawn);
        }
        Ok(found)
    }

    /// Shows these at once, and waits until all is there.
    fn set(&self, views: &[View]) -> Result<(), Failure> {
        let mut views = views.to_vec();
        views.iter_mut().for_each(|view| view.update = None);
        self.viewer.show(views);
        self.next(Duration::from_secs(60))?.ok_or("no picture")?;
        self.rest()?;
        Ok(())
    }
}

fn view(id: usize, model: &Path, size: (u32, u32), angle: (f32, f32)) -> Result<View, Failure> {
    let outline = Outline::read(model).map_err(|e| e.detail().to_owned())?;
    Ok(View {
        id: id as u64,
        model: model.into(),
        width: size.0,
        height: size.1,
        camera: Camera::filling(&outline, &PITCHES, angle, size),
        pitches: PITCHES.to_vec(),
        update: Some(MORPH),
    })
}

fn main() -> Result<(), Failure> {
    let (options, paths): (Vec<String>, Vec<String>) =
        std::env::args().skip(1).partition(|a| a.starts_with("--"));
    let mut size = LARGE;
    for text in options.iter().filter_map(|o| o.strip_prefix("--size=")) {
        let (width, height) = text.split_once('x').ok_or("no size")?;
        size = (width.parse()?, height.parse()?);
    }
    let mut paths = paths.into_iter().map(PathBuf::from);
    let out = paths.next().ok_or("no folder")?;
    let models: Vec<PathBuf> = paths.collect();
    if models.len() < 2 {
        return Err("no two models".into());
    }
    if options.iter().any(|o| o == "--time") {
        measure(&models, size)
    } else {
        pictures(&out, &models, size)
    }
}

fn pictures(out: &Path, models: &[PathBuf], size: (u32, u32)) -> Result<(), Failure> {
    let stage = Stage::new();
    stage.set(&[view(0, &models[0], size, ANGLE)?])?;

    let mut found = Vec::new();
    for (index, model) in models.iter().enumerate().skip(1) {
        stage.viewer.show(vec![view(0, model, size, ANGLE)?]);
        // The next one is asked for in the middle of this one.
        while index < models.len() - 1 && found.len() < 25 {
            found.push(stage.next(Duration::from_secs(60))?.ok_or("no picture")?);
        }
    }
    found.extend(stage.rest()?);
    if found.is_empty() {
        println!("nothing to be seen");
        return Ok(());
    }
    // Until it began the old model was only drawn for its new size in the picture.
    let gaps = found.windows(2).rev();
    let count = 1 + gaps
        .take_while(|pair| pair[1].0 - pair[0].0 < FRAME * 3)
        .count();
    let film = &found[found.len() - count..];
    println!("{count} pictures in {:?}", film[count - 1].0 - film[0].0);

    let frames = out.join("frames");
    let _ = fs::remove_dir_all(&frames);
    fs::create_dir_all(&frames)?;
    let small = (WIDTH.min(size.0), WIDTH.min(size.0) * size.1 / size.0);
    let mut sheet = RgbaImage::new(small.0 * 5, small.1 * 2);
    let picture = |drawn: &Drawn| {
        RgbaImage::from_raw(size.0, size.1, drawn.pixels.clone()).ok_or("another size")
    };
    for index in 0..10 {
        let drawn = picture(&film[index * (count - 1) / 9].1)?;
        let drawn = imageops::resize(&drawn, small.0, small.1, FilterType::Triangle);
        let (column, row) = (index as u32 % 5, index as u32 / 5);
        let (x, y) = (column * small.0, row * small.1);
        imageops::replace(&mut sheet, &drawn, x.into(), y.into());
    }
    sheet.save(out.join("sheet.png"))?;
    for (index, (_, drawn)) in film.iter().enumerate() {
        picture(drawn)?.save(frames.join(format!("{index:03}.png")))?;
    }
    Ok(())
}

/// The large view, then three tiles among 18: first left alone, then with the camera turned all the time, from before the
/// new model is asked for until after the end.
fn measure(models: &[PathBuf], size: (u32, u32)) -> Result<(), Failure> {
    let stage = Stage::new();
    let last = models.len() - 1;
    let large = |new: bool| view(0, &models[if new { last } else { 0 }], size, ANGLE);
    let tiles = |new: bool| {
        let views = (0..18).map(|id| {
            let model = match id {
                0..3 if new => last,
                0..3 => 0,
                _ => id % models.len(),
            };
            view(id, &models[model], TILE, ANGLE)
        });
        views.collect::<Result<Vec<_>, Failure>>()
    };
    let cases: [(&str, [Vec<View>; 2]); 2] = [
        ("large view", [vec![large(false)?], vec![large(true)?]]),
        ("three tiles of 18", [tiles(false)?, tiles(true)?]),
    ];
    for (name, [old, new]) in &cases {
        println!("{name}, {} x {}", old[0].width, old[0].height);
        let (mut stills, mut gaps) = (Vec::new(), Vec::new());
        for _ in 0..5 {
            stage.set(old)?;
            let asked = Instant::now();
            stage.viewer.show(new.clone());
            let found = stage.rest()?;
            let times: Vec<Instant> = found
                .iter()
                .filter(|(_, d)| d.id == 0)
                .map(|f| f.0)
                .collect();
            // The first is still the old model, for the new camera.
            let Some(times) = times.get(1..).filter(|times| !times.is_empty()) else {
                return Err("nothing to be seen".into());
            };
            stills.push(times[0] - asked);
            gaps.extend(times.windows(2).map(|w| w[1] - w[0]));
        }
        println!("  loaded and matched before it began: {stills:.0?}");
        tell("from picture to picture", &mut gaps);

        // As a hand that turns it, at the pace of a screen. What counts is how long the picture takes to follow.
        let mut waits = [Vec::new(), Vec::new(), Vec::new()];
        for _ in 0..5 {
            stage.set(old)?;
            let begun = Instant::now();
            let mut views = old.clone();
            let mut turned = 0.0;
            for step in 0u32.. {
                let time = begun.elapsed();
                if time > MORPH * 3 {
                    break;
                }
                let due = begun + FRAME * step;
                thread::sleep(due.saturating_duration_since(Instant::now()));
                let is_new = time > MORPH / 2;
                turned += 3.0;
                views.clone_from(if is_new { new } else { old });
                for view in &mut views {
                    view.camera.turn(turned, 0.0);
                }
                let asked = Instant::now();
                stage.viewer.show(views.clone());
                let mut left = views.len();
                while left > 0 {
                    let (_, drawn) = stage.next(Duration::from_secs(60))?.ok_or("no picture")?;
                    let camera = views[drawn.id as usize].camera;
                    left -= usize::from(drawn.camera == camera);
                }
                let phase = match time {
                    _ if time < MORPH / 2 => 0,
                    _ if time < MORPH * 2 => 1,
                    _ => 2,
                };
                waits[phase].push(asked.elapsed());
            }
            stage.rest()?;
        }
        let [before, during, after] = &mut waits;
        tell("turned, nothing changes", before);
        tell("turned, loading until the end of the update", during);
        tell("turned, after that", after);
    }
    println!("{} MB on the card at the end", stage.viewer.memory() >> 20);
    Ok(())
}

fn tell(name: &str, times: &mut [Duration]) {
    times.sort();
    let at = |part: f64| times[((times.len() - 1) as f64 * part) as usize].as_secs_f64() * 1000.0;
    println!(
        "  {name}: median {:.1} ms, 99th percentile {:.1} ms, worst {:.1} ms ({} pictures)",
        at(0.5),
        at(0.99),
        at(1.0),
        times.len()
    );
}
