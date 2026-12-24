//! One picture with the reference and the results of one angle side by side.

use std::path::{Path, PathBuf};

use bench::{Experiment, Result, Run, State, Store, View};
use image::imageops::{self, FilterType};
use image::{DynamicImage, ImageReader, Rgba, RgbaImage};
use serde_json::{Value, json};

use super::experiment;
use crate::Output;
use crate::args::Args;
use crate::report;

/// The side of one picture in the grid, the most pictures in a row and the space between them.
const CELL: u32 = 512;
const ACROSS: u32 = 5;
const GAP: u32 = 8;
/// Frames of the turntable of `blender/photograph.py`.
const FRAMES: u32 = 36;

/// Which picture of each result.
enum Angle<'a> {
    View(&'a View),
    /// The number of a frame of the turntable.
    Turn(u32),
}

impl Angle<'_> {
    fn file(&self, run: &Run) -> PathBuf {
        let shots = run.dir.join("shots");
        match self {
            Self::View(view) => shots.join(format!("{}.png", view.name)),
            Self::Turn(frame) => shots.join("turn").join(format!("{frame:02}.png")),
        }
    }

    /// The view whose reference belongs to this angle, if the case has one.
    fn reference<'e>(&self, experiment: &'e Experiment) -> Option<&'e View> {
        experiment.case.views.iter().find(|v| {
            v.reference.is_some()
                && match self {
                    Self::View(view) => v.name == view.name,
                    Self::Turn(frame) => {
                        (v.yaw - (*frame * 360 / FRAMES) as f32).rem_euclid(360.0) < 0.5
                    }
                }
        })
    }
}

/// The runs asked for, in that order; else all that are done, by version and number.
fn chosen<'e>(
    experiment: &'e Experiment,
    asked: Option<&str>,
    skipped: &mut Vec<Value>,
) -> Result<Vec<&'e Run>> {
    if let Some(list) = asked {
        return list
            .split(',')
            .map(|id| {
                let run = experiment
                    .runs
                    .iter()
                    .find(|r| r.id == id)
                    .ok_or_else(|| format!("there is no run \"{id}\""))?;
                if run.outcome.state != State::Done {
                    return Err(format!(
                        "\"{id}\" has no pictures: it is {}",
                        report::state_name(run.outcome.state)
                    ));
                }
                Ok(run)
            })
            .collect();
    }
    let mut runs: Vec<&Run> = experiment.runs.iter().collect();
    runs.sort_by_key(|r| {
        (
            experiment.versions.iter().position(|v| v.id == r.version),
            r.number,
        )
    });
    runs.retain(|run| {
        let done = run.outcome.state == State::Done;
        if !done {
            skipped.push(json!({ "run": run.id, "state": report::state_name(run.outcome.state) }));
        }
        done
    });
    Ok(runs)
}

fn load(file: &Path) -> Result<DynamicImage> {
    ImageReader::open(file)
        .and_then(ImageReader::with_guessed_format)
        .map_err(|e| format!("{}: {e}", file.display()))?
        .decode()
        .map_err(|e| format!("{}: {e}", file.display()))
}

/// The pictures in rows of `ACROSS`, each in its square, in this order.
fn grid(files: &[PathBuf]) -> Result<RgbaImage> {
    let count = files.len() as u32;
    let (across, down) = (count.min(ACROSS), count.div_ceil(ACROSS));
    let side = |n: u32| n * CELL + (n - 1) * GAP;
    let mut all = RgbaImage::from_pixel(side(across), side(down), Rgba([255, 255, 255, 255]));
    for (i, file) in (0..).zip(files) {
        let picture = load(file)?
            .resize(CELL, CELL, FilterType::Triangle)
            .to_rgba8();
        // The grey of the renders, under what a reference leaves open.
        let mut cell = RgbaImage::from_pixel(CELL, CELL, Rgba([124, 124, 124, 255]));
        let (x, y) = ((CELL - picture.width()) / 2, (CELL - picture.height()) / 2);
        imageops::overlay(&mut cell, &picture, x.into(), y.into());
        let (x, y) = (i % ACROSS * (CELL + GAP), i / ACROSS * (CELL + GAP));
        imageops::replace(&mut all, &cell, x.into(), y.into());
    }
    Ok(all)
}

pub fn compare(args: Args) -> Result<Output> {
    let id = args.word("the id of the benchmark")?;
    let out = std::path::absolute(args.need("out")?).map_err(|e| format!("--out: {e}"))?;
    if !out
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("png"))
    {
        return Err("--out is a .png file".into());
    }
    let store = Store::find()?;
    let experiment = experiment(&store, id)?;
    let angle = match (args.get("view")?, args.number::<f32>("turn")?) {
        (Some(name), None) => Angle::View(
            experiment
                .case
                .views
                .iter()
                .find(|v| v.name == name)
                .ok_or_else(|| {
                    let names: Vec<_> = experiment.case.views.iter().map(|v| &*v.name).collect();
                    format!("there is no view \"{name}\": {}", names.join(", "))
                })?,
        ),
        (None, Some(degrees)) if degrees.is_finite() => Angle::Turn(
            (degrees.rem_euclid(360.0) / (360.0 / FRAMES as f32)).round() as u32 % FRAMES,
        ),
        _ => return Err("give --view <name> or --turn <degrees>".into()),
    };
    let mut skipped = Vec::new();
    let runs = chosen(&experiment, args.get("runs")?, &mut skipped)?;
    if runs.is_empty() {
        return Err("no run of this benchmark has pictures yet".into());
    }

    let mut columns = Vec::new();
    let mut files = Vec::new();
    if let Some((view, reference)) = angle
        .reference(&experiment)
        .and_then(|v| Some((v, v.reference.as_ref()?)))
    {
        let file = experiment.case_dir.join(reference);
        columns
            .push(json!({ "kind": "reference", "view": view.name, "path": report::path(&file) }));
        files.push(file);
    }
    for run in runs {
        let file = angle.file(run);
        columns.push(json!({
            "kind": "result",
            "run": run.id,
            "version": run.version,
            "path": report::path(&file),
        }));
        files.push(file);
    }
    for (i, column) in (0..).zip(&mut columns) {
        column["row"] = json!(i / ACROSS);
        column["column"] = json!(i % ACROSS);
    }
    let picture = grid(&files)?;
    if let Some(folder) = out.parent() {
        std::fs::create_dir_all(folder).map_err(|e| format!("{}: {e}", folder.display()))?;
    }
    picture
        .save(&out)
        .map_err(|e| format!("{}: {e}", out.display()))?;

    let mut value = json!({
        "out": report::path(&out),
        "width": picture.width(),
        "height": picture.height(),
        "cell": CELL,
        "pictures": columns,
        "skipped": skipped,
    });
    if experiment.hides_names() {
        value["note"] = json!(report::HIDDEN);
    }
    match angle {
        Angle::View(view) => value["view"] = json!(view.name),
        Angle::Turn(frame) => value["turn"] = json!(frame * 360 / FRAMES),
    }
    Ok(Output::Json(value))
}
