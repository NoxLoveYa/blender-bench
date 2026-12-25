//! Draws how one version of a model turns into the next, without a window:
//! `cargo run --release -p viewer --example morph -- <folder> <a.glb> <b.glb> [<c.glb> ...]`
//!
//! `sheet.png` holds ten moments of it and `frames` all pictures. Each further model is asked for while the one before
//! it still turns. With `--time` it measures instead, and draws nothing.

use std::error::Error;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

use image::RgbaImage;
use viewer::{Camera, Drawn, Event, MORPH, Outline, View, Viewer};

type Failure = Box<dyn Error>;

const PITCHES: [f32; 3] = [0.0, 90.0, 25.0];
const ANGLE: (f32, f32) = (35.0, 20.0);
const SIZE: (u32, u32) = (480, 400);
const SMALL: (u32, u32) = (400, 260);

struct Stage {
    viewer: Viewer,
    events: Receiver<Event>,
}

impl Stage {
    fn new() -> Self {
        let (tell, events) = mpsc::channel();
        let viewer = Viewer::start(move |event| {
            let _ = tell.send(event);
        });
        Self { viewer, events }
    }

    /// The next picture, or None when nothing came for so long.
    fn next(&self, patience: Duration) -> Result<Option<Drawn>, Failure> {
        match self.events.recv_timeout(patience) {
            Ok(Event::Drawn(drawn)) => Ok(Some(drawn)),
            Ok(Event::Failed { model, error }) => {
                Err(format!("{}: {error} ({})", model.display(), error.detail()).into())
            }
            Ok(Event::Lost(error)) => Err(format!("{error} ({})", error.detail()).into()),
            Err(_) => Ok(None),
        }
    }

    /// All pictures until nothing comes any more, with their times.
    fn rest(&self) -> Result<Vec<(Instant, Drawn)>, Failure> {
        let mut found = Vec::new();
        while let Some(drawn) = self.next(Duration::from_millis(1500))? {
            found.push((Instant::now(), drawn));
        }
        Ok(found)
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
    let mut arguments: Vec<String> = std::env::args().skip(1).collect();
    let time = arguments.iter().any(|a| a == "--time");
    arguments.retain(|a| a != "--time");
    let mut paths = arguments.into_iter().map(PathBuf::from);
    let out = paths.next().ok_or("no folder")?;
    let models: Vec<PathBuf> = paths.collect();
    if models.len() < 2 {
        return Err("no two models".into());
    }
    if time {
        measure(&models)
    } else {
        pictures(&out, &models)
    }
}

fn pictures(out: &Path, models: &[PathBuf]) -> Result<(), Failure> {
    let stage = Stage::new();
    stage.viewer.show(vec![view(0, &models[0], SIZE, ANGLE)?]);
    stage.next(Duration::from_secs(60))?.ok_or("no picture")?;
    stage.rest()?;

    let mut found = Vec::new();
    for (index, model) in models.iter().enumerate().skip(1) {
        stage.viewer.show(vec![view(0, model, SIZE, ANGLE)?]);
        // The next one is asked for in the middle of this one.
        while index < models.len() - 1 && moving(&found) < MORPH / 2 {
            let drawn = stage.next(Duration::from_secs(60))?.ok_or("no picture")?;
            found.push((Instant::now(), drawn));
        }
    }
    found.extend(stage.rest()?);
    let (end, _) = found.last().ok_or("no picture")?;
    let start = found[found.len() - pace(&found)..][0].0;
    println!("{} pictures in {:?}", found.len(), *end - start);

    let frames = out.join("frames");
    fs::create_dir_all(&frames)?;
    let (width, height) = SIZE;
    let mut sheet = RgbaImage::new(width * 5, height * 2);
    let picture = |drawn: &Drawn| {
        RgbaImage::from_raw(width, height, drawn.pixels.clone()).ok_or("a picture of another size")
    };
    for index in 0..10 {
        let moment = start + (*end - start).mul_f32(index as f32 / 9.0);
        let nearest = found.iter().min_by_key(|(at, _)| {
            at.saturating_duration_since(moment)
                .max(moment.saturating_duration_since(*at))
        });
        let (_, drawn) = nearest.ok_or("no picture")?;
        let place = (index % 5 * width, index / 5 * height);
        image::imageops::replace(&mut sheet, &picture(drawn)?, place.0.into(), place.1.into());
    }
    sheet.save(out.join("sheet.png"))?;
    // 30 in a second, for a film.
    let count = ((*end - start).as_secs_f32() * 30.0) as u32;
    for index in 0..=count {
        let moment = start + Duration::from_secs_f32(index as f32 / 30.0);
        let after = found.iter().find(|(at, _)| *at >= moment);
        let (_, drawn) = after.or(found.last()).ok_or("no picture")?;
        picture(drawn)?.save(frames.join(format!("{index:03}.png")))?;
    }
    Ok(())
}

/// How many of the last pictures came one right after another.
fn pace(found: &[(Instant, Drawn)]) -> usize {
    let gaps = found.windows(2).rev();
    1 + gaps
        .take_while(|pair| pair[1].0 - pair[0].0 < Duration::from_millis(150))
        .count()
}

fn moving(found: &[(Instant, Drawn)]) -> Duration {
    match found {
        [] => Duration::ZERO,
        [.., (last, _)] => *last - found[found.len() - pace(found)].0,
    }
}

fn measure(models: &[PathBuf]) -> Result<(), Failure> {
    let stage = Stage::new();
    // Three viewports turn into the last model; the rest shows all of them.
    let views = |turned: bool, angle| -> Result<Vec<View>, Failure> {
        let last = models.len() - 1;
        (0..18)
            .map(|id| {
                let model = match id {
                    0..3 if turned => last,
                    0..3 => 0,
                    _ => id % models.len(),
                };
                view(id, &models[model], SMALL, angle)
            })
            .collect()
    };
    let (olds, news) = (views(false, ANGLE)?, views(true, ANGLE)?);
    for round in ["first", "second"] {
        stage
            .viewer
            .show(olds.iter().cloned().map(swapped).collect());
        stage.next(Duration::from_secs(60))?.ok_or("no picture")?;
        stage.rest()?;
        let asked = Instant::now();
        stage.viewer.show(news.clone());
        let found = stage.rest()?;
        let (end, _) = found.last().ok_or("no picture")?;
        let each = MORPH.as_secs_f32() * 1000.0 / (found.len() as f32 / 3.0);
        println!("{round} update: a picture of three viewports each {each:.1} ms");
        println!("  they stood still for {:?}", *end - asked - MORPH);
    }
    stage.viewer.show(olds.into_iter().map(swapped).collect());
    stage.rest()?;
    let mut turned = news;
    let mut times = Vec::new();
    let begun = Instant::now();
    while begun.elapsed() < MORPH.mul_f32(1.2) {
        for view in &mut turned {
            view.camera.turn(4.0, 0.2);
        }
        let asked = Instant::now();
        stage.viewer.show(turned.clone());
        for _ in 0..turned.len() {
            stage.next(Duration::from_secs(60))?.ok_or("no picture")?;
        }
        times.push(asked.elapsed().as_secs_f64() * 1000.0);
    }
    times.sort_by(f64::total_cmp);
    println!(
        "all 18 turned while three change: median {:.1} ms, longest {:.1} ms",
        times[times.len() / 2],
        times[times.len() - 1]
    );
    println!("{} MB on the card at the end", stage.viewer.memory() >> 20);
    Ok(())
}

fn swapped(view: View) -> View {
    View {
        update: None,
        ..view
    }
}
