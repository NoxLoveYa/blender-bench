//! The folder and the prompt of one pass. Nothing in either tells a version, a model, a run or where a file was:
//! results have random letters, and every picture is written anew, without the text that Blender puts into a PNG.

use std::fmt::Write;
use std::fs::{self, File};
use std::io::{BufWriter, Write as _};
use std::path::Path;

use image::codecs::jpeg::JpegEncoder;
use image::{DynamicImage, ImageReader, Rgb, RgbImage};

use crate::files::{at, entries};
use crate::freeze::{check_links, frames_dir, is_video, lies_in};
use crate::letters::{letter, shuffled};
use crate::{Experiment, Result, Run};

const PROMPT: &str = include_str!("prompt.md");
/// How the pictures reach a reviewer that opens files, and one that gets them attached and can open nothing:
/// `{pictures}` and `{look}` of the prompt.
const OPENED: [&str; 2] = [
    "The paths are in your current folder. Open them with the Read tool.",
    "Open EVERY picture listed above",
];
const ATTACHED: [&str; 2] = [
    "They are attached to this message in the order of the lists below: the first attached picture is the first one \
     listed, and so on, and each comes with its path. You cannot open files, and need not.",
    "Look at EVERY attached picture",
];
/// JPEG, because all pictures of a pass go into one request: as PNG, a few results are over its size limit.
// shortcut: one session sees all pictures; past about 40 results they may not fit, then score in groups.
const QUALITY: u8 = 95;
/// The grey of the renders, under what a reference leaves open.
const GREY: u8 = 124;
/// Turntable angles halfway between the sides, on its steps of 10 degrees; shown when no view is near them.
const BETWEEN: [u32; 4] = [40, 140, 220, 320];

pub struct Blind {
    /// Letter and run id, in the order of the letters.
    pub labels: Vec<(String, String)>,
    pub prompt: String,
    /// The pictures the prompt lists, in its order, relative to the folder.
    pub pictures: Vec<String>,
}

fn is_one_of(file: &Path, kinds: &[&str]) -> bool {
    file.extension()
        .is_some_and(|e| kinds.iter().any(|k| e.eq_ignore_ascii_case(k)))
}

/// Writes a picture as `<folder>/<name>.jpg` and gives that file name; a kind that is not read here keeps its bytes
/// and its ending. A new file either way: a copy would keep the time of the old one.
fn put(from: &Path, folder: &Path, name: &str) -> Result<String> {
    fs::create_dir_all(folder).map_err(at(folder))?;
    if !is_one_of(from, &["png", "jpg", "jpeg"]) {
        let ending = from.extension().unwrap_or_default().to_string_lossy();
        let file = format!("{name}.{ending}");
        let bytes = fs::read(from).map_err(at(from))?;
        fs::write(folder.join(&file), bytes).map_err(at(folder))?;
        return Ok(file);
    }
    let picture: DynamicImage = ImageReader::open(from)
        .and_then(ImageReader::with_guessed_format)
        .map_err(at(from))?
        .decode()
        .map_err(|e| format!("{}: {e}", from.display()))?;
    let picture = picture.to_rgba8();
    let flat = RgbImage::from_fn(picture.width(), picture.height(), |x, y| {
        let [r, g, b, a] = picture.get_pixel(x, y).0;
        let over = |c: u8| {
            ((u32::from(c) * u32::from(a) + u32::from(GREY) * u32::from(255 - a)) / 255) as u8
        };
        Rgb([over(r), over(g), over(b)])
    });
    let file = format!("{name}.jpg");
    let target = folder.join(&file);
    let mut out = BufWriter::new(File::create(&target).map_err(at(&target))?);
    JpegEncoder::new_with_quality(&mut out, QUALITY)
        .encode_image(&flat)
        .map_err(|e| format!("{}: {e}", target.display()))?;
    // Dropping would swallow the error of the last bytes.
    out.flush().map_err(at(&target))?;
    Ok(file)
}

/// The name of the next picture's copy: a number, so that no two source names can fall on one file.
fn numbered(pictures: &[String]) -> String {
    format!("{:02}", pictures.len() + 1)
}

fn name_of(file: &Path) -> String {
    file.file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}

/// A file of the frozen case, and none of elsewhere on the PC, goes to a reviewer.
fn check_in_case(experiment: &Experiment, file: &Path) -> Result<()> {
    if lies_in(&experiment.case_dir, file)? {
        Ok(())
    } else {
        Err(format!("{} leads out of the case folder", file.display()))
    }
}

/// The case's pictures that are not the reference of a view, the frames of a video among them; each is listed with
/// the name it had under `shown`, and copied into `to`.
fn other_references(
    experiment: &Experiment,
    from: &Path,
    to: &Path,
    shown: &str,
    lines: &mut String,
    pictures: &mut Vec<String>,
) -> Result<()> {
    let of_a_view = |file: &Path| {
        experiment
            .case
            .views
            .iter()
            .filter_map(|v| v.reference.as_ref())
            .any(|r| experiment.case_dir.join(r) == file)
    };
    for file in entries(from)? {
        let name = name_of(&file);
        if file.is_dir() {
            let inner = format!("{shown}{name}/");
            let mut frames = String::new();
            other_references(experiment, &file, to, &inner, &mut frames, pictures)?;
            if let Some(video) = name.strip_suffix("-frames") {
                let _ = writeln!(
                    lines,
                    "- The next files are frames of a video of the reference ({video}), evenly spaced and in order:"
                );
            }
            lines.push_str(&frames);
        } else if !of_a_view(&file)
            && !(is_video(&file) && frames_dir(&file).is_dir())
            && is_one_of(&file, &["png", "jpg", "jpeg", "webp", "gif"])
        {
            check_in_case(experiment, &file)?;
            let written = put(&file, to, &numbered(pictures))?;
            let _ = writeln!(lines, "- refs/{written}: \"{shown}{name}\"");
            pictures.push(format!("refs/{written}"));
        }
    }
    Ok(())
}

fn angle(yaw: f32, pitch: f32) -> String {
    format!("yaw {yaw}, pitch {pitch}")
}

/// Fills `folder` for one pass over these runs, which all have pictures. `attached`: the reviewer gets the pictures
/// with the prompt and does not open them.
pub fn fill(
    folder: &Path,
    experiment: &Experiment,
    runs: &[&Run],
    attached: bool,
) -> Result<Blind> {
    let task = experiment.case_dir.join("prompt.md");
    let task = fs::read_to_string(&task).map_err(at(&task))?;

    let mut reference = String::new();
    let mut pictures = Vec::new();
    for view in &experiment.case.views {
        if let Some(file) = &view.reference {
            let file = experiment.case_dir.join(file);
            check_in_case(experiment, &file)?;
            let written = put(&file, &folder.join("reference"), &numbered(&pictures))?;
            pictures.push(format!("reference/{written}"));
            let _ = writeln!(
                reference,
                "- reference/{written}: the view \"{}\" ({})",
                view.name,
                angle(view.yaw, view.pitch)
            );
        }
    }
    let refs = experiment.case_dir.join("refs");
    // Before the walk, which would follow a junction.
    check_links(&refs)?;
    other_references(
        experiment,
        &refs,
        &folder.join("refs"),
        "",
        &mut reference,
        &mut pictures,
    )?;
    if reference.is_empty() {
        reference = "There are no reference pictures: judge against the task's words.\n".into();
    }

    // The turntable angles that no view shows from about the same height.
    let turns: Vec<u32> = BETWEEN
        .into_iter()
        .filter(|&yaw| {
            !experiment.case.views.iter().any(|v| {
                let apart = (v.yaw - yaw as f32).rem_euclid(360.0);
                v.pitch.abs() < 45.0 && apart.min(360.0 - apart) <= 10.0
            })
        })
        .collect();

    let mut labels = Vec::new();
    let mut results = String::new();
    for (n, run) in shuffled(runs.to_vec()).into_iter().enumerate() {
        let letter = letter(n);
        let shots = run.dir.join("shots");
        let target = folder.join(&letter);
        let _ = writeln!(results, "### {letter}\n");
        if let Some(checks) = &run.outcome.checks {
            let [width, depth, height] = checks.size;
            let _ = writeln!(
                results,
                "Facts: width {width} m, depth {depth} m, height {height} m; {} triangles.\n",
                checks.triangles
            );
        }
        for view in &experiment.case.views {
            let from = shots.join(format!("{}.png", view.name));
            let written = put(&from, &target, &numbered(&pictures))?;
            pictures.push(format!("{letter}/{written}"));
            let _ = writeln!(
                results,
                "- {letter}/{written}: the view \"{}\" ({})",
                view.name,
                angle(view.yaw, view.pitch)
            );
        }
        for &yaw in &turns {
            let from = shots.join("turn").join(format!("{:02}.png", yaw / 10));
            let written = put(&from, &target, &numbered(&pictures))?;
            pictures.push(format!("{letter}/{written}"));
            let _ = writeln!(
                results,
                "- {letter}/{written}: turned to {}, with no reference picture",
                angle(yaw as f32, 10.0)
            );
        }
        results.push('\n');
        labels.push((letter, run.id.clone()));
    }

    let letters: Vec<&str> = labels.iter().map(|(letter, _)| &**letter).collect();
    // The task goes in last, so that nothing in it is taken for a mark of the form.
    let [how, look] = if attached { ATTACHED } else { OPENED };
    let prompt = PROMPT
        .replace("{pictures}", how)
        .replace("{look}", look)
        .replace("{reference}", reference.trim_end())
        .replace("{results}", &results)
        .replace("{labels}", &letters.join(", "))
        .replace("{task}", task.trim_end());
    Ok(Blind {
        labels,
        prompt,
        pictures,
    })
}
