//! Draws models into PNGs and measures, without a window:
//! `cargo run --release -p viewer --example measure -- <folder for the PNGs> <a.glb> [<b.glb> ...]`
//!
//! `--no-speed` leaves out the measuring.

use std::error::Error;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

use viewer::{Camera, Drawn, Event, View, Viewer};

/// Yaw, pitch and side of the pictures: those of the flat ones first, then what only a viewer shows.
const SHOTS: [(&str, f32, f32, f32, u32, u32); 8] = [
    ("three-quarter", 35.0, 25.0, 1.0, 768, 768),
    ("front", 0.0, 0.0, 1.0, 768, 768),
    ("top", 0.0, 90.0, 1.0, 768, 768),
    ("turn-04", 40.0, 10.0, 1.0, 512, 512),
    ("back", 200.0, 15.0, 1.0, 768, 768),
    ("below", 30.0, -40.0, 1.0, 768, 768),
    ("small", 35.0, 25.0, 1.0, 400, 260),
    ("near", 35.0, 25.0, 3.0, 900, 700),
];
const PITCHES: [f32; 6] = [0.0, 0.0, 0.0, 0.0, 90.0, 25.0];

struct Bench {
    viewer: Viewer,
    events: Receiver<Event>,
}

impl Bench {
    fn new() -> Self {
        let (tell, events) = mpsc::channel();
        let viewer = Viewer::start(move |event| {
            let _ = tell.send(event);
        });
        Self { viewer, events }
    }

    fn next(&self) -> Result<Drawn, Box<dyn Error>> {
        match self.events.recv_timeout(Duration::from_secs(120))? {
            Event::Drawn(drawn) => Ok(drawn),
            Event::Failed { model, error } => {
                Err(format!("{}: {error} ({})", model.display(), error.detail()).into())
            }
            Event::Lost(error) => Err(format!("{error} ({})", error.detail()).into()),
        }
    }
}

fn view(id: usize, model: &Path, (width, height): (u32, u32), camera: Camera) -> View {
    View {
        id: id as u64,
        model: model.into(),
        width,
        height,
        camera,
        pitches: PITCHES.to_vec(),
        update: None,
    }
}

fn main() -> Result<(), Box<dyn Error>> {
    let mut arguments: Vec<String> = std::env::args().skip(1).collect();
    let speed = !arguments.iter().any(|a| a == "--no-speed");
    arguments.retain(|a| a != "--no-speed");
    let mut paths = arguments.into_iter().map(PathBuf::from);
    let out = paths.next().ok_or("no folder for the PNGs")?;
    let models: Vec<PathBuf> = paths.collect();
    if models.is_empty() {
        return Err("no model".into());
    }
    fs::create_dir_all(&out)?;
    shots(&out, &models)?;
    if speed {
        let copies = out.join("copies");
        fs::create_dir_all(&copies)?;
        let result = measure(&copies, &models);
        fs::remove_dir_all(&copies)?;
        result?;
    }
    Ok(())
}

fn shots(out: &Path, models: &[PathBuf]) -> Result<(), Box<dyn Error>> {
    let bench = Bench::new();
    for (number, model) in models.iter().enumerate() {
        for (name, yaw, pitch, zoom, width, height) in SHOTS {
            let mut camera = Camera::at(yaw, pitch);
            camera.zoom = zoom;
            // One size at a time, so that each has the textures of its size.
            bench
                .viewer
                .show(vec![view(0, model, (width, height), camera)]);
            let mut drawn = bench.next()?;
            while let Ok(Event::Drawn(sharper)) =
                bench.events.recv_timeout(Duration::from_millis(1500))
            {
                drawn = sharper;
            }
            let file = out.join(format!("{number}-{name}.png"));
            image::save_buffer(
                file,
                &drawn.pixels,
                drawn.width,
                drawn.height,
                image::ColorType::Rgba8,
            )?;
        }
    }
    Ok(())
}

fn measure(copies: &Path, models: &[PathBuf]) -> Result<(), Box<dyn Error>> {
    let mut paths = Vec::new();
    for (number, model) in models.iter().cycle().take(18).enumerate() {
        let path = copies.join(format!("{number}.glb"));
        fs::copy(model, &path)?;
        paths.push(path);
    }
    let started = Instant::now();
    let bench = Bench::new();
    let load = |count: usize, size, started: Instant| -> Result<(), Box<dyn Error>> {
        let views = |camera| -> Vec<View> {
            let paths = paths.iter().take(count).enumerate();
            paths.map(|(i, path)| view(i, path, size, camera)).collect()
        };
        bench.viewer.show(views(Camera::default()));
        for i in 0..count {
            bench.next()?;
            if i == 0 || i == count - 1 {
                println!("  model {} seen after {:?}", i + 1, started.elapsed());
            }
        }
        // Whatever becomes sharper has time to do so.
        while bench.events.recv_timeout(Duration::from_secs(2)).is_ok() {}
        println!("  {} MB on the card", bench.viewer.memory() >> 20);
        let mut camera = Camera::default();
        let mut times = Vec::new();
        for _ in 0..200 {
            camera.turn(5.0, 0.4);
            let started = Instant::now();
            bench.viewer.show(views(camera));
            for _ in 0..count {
                bench.next()?;
            }
            times.push(started.elapsed().as_secs_f64() * 1000.0);
        }
        // The first makes the textures to draw on.
        println!("  first turn {:.1} ms", times.remove(0));
        times.sort_by(f64::total_cmp);
        let at = |part: f64| times[(times.len() as f64 * part) as usize];
        println!(
            "  a turn of all: median {:.1} ms, 95% under {:.1} ms, longest {:.1} ms",
            at(0.5),
            at(0.95),
            times[times.len() - 1]
        );
        Ok(())
    };
    println!("18 of 400 x 260, from nothing, the device included");
    load(18, (400, 260), started)?;
    println!("9 of 400 x 260");
    load(9, (400, 260), Instant::now())?;
    println!("2 of 900 x 700");
    load(2, (900, 700), Instant::now())?;
    println!("1 of 1800 x 1200");
    load(1, (1800, 1200), Instant::now())?;
    Ok(())
}
