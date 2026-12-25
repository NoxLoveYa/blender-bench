//! The text a build gets: the case's prompt, a footer that is the same for all versions, and the agent prompt.

use std::fmt::Write;
use std::io::ErrorKind;
use std::path::Path;

use crate::files::{at, entries, write_text};
use crate::freeze::is_video;
use crate::{Case, Experiment, Result};

/// `agent.md` without its frontmatter.
pub fn without_frontmatter(text: &str) -> &str {
    let text = text.trim_start_matches('\u{feff}');
    let mut lines = text.split_inclusive('\n');
    let Some(first) = lines.next().filter(|l| l.trim_end() == "---") else {
        return text;
    };
    let mut skipped = first.len();
    for line in lines {
        skipped += line.len();
        if line.trim_end() == "---" {
            return text[skipped..].trim_start();
        }
    }
    text
}

fn angle(yaw: f32, pitch: f32) -> String {
    format!("yaw {yaw}, pitch {pitch}")
}

/// What is in `refs/`, one line for each file.
fn references(case: &Case, case_dir: &Path) -> Result<String> {
    let mut lines = String::new();
    for file in entries(&case_dir.join("refs"))? {
        let name = file
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        if file.is_dir() {
            if let Some(video) = name.strip_suffix("-frames") {
                let count = entries(&file)?.len();
                let _ = writeln!(
                    lines,
                    "- refs/{name}/01.png to {count:02}.png: {count} frames, evenly spaced and in order, of the video \
                     {video}"
                );
            } else {
                let _ = writeln!(lines, "- refs/{name}/");
            }
        } else if !is_video(&file) {
            let views: Vec<_> = case
                .views
                .iter()
                .filter(|v| {
                    v.reference
                        .as_ref()
                        .is_some_and(|r| case_dir.join(r) == file)
                })
                .map(|v| format!("the view \"{}\" ({})", v.name, angle(v.yaw, v.pitch)))
                .collect();
            if views.is_empty() {
                let _ = writeln!(lines, "- refs/{name}");
            } else {
                let _ = writeln!(lines, "- refs/{name}: {}", views.join(", "));
            }
        }
    }
    if lines.is_empty() {
        return Ok("There are no reference pictures.".into());
    }
    Ok(format!(
        "Reference files. Angles are in degrees: yaw 0 looks at the front, 90 at the model's left side; pitch is \
         above the horizon.\n{lines}"
    ))
}

/// How to run Blender, the same for every build of a benchmark, with skills or without.
const RUNNING_BLENDER: &str = include_str!("running-blender.md");
const FROZEN: &str = "running-blender.md";

/// Keeps the text in the experiment, so that all its builds get the same one, also after an update of this program.
pub fn freeze(experiment: &Path) -> Result<()> {
    write_text(&experiment.join(FROZEN), RUNNING_BLENDER)
}

/// What `freeze` kept; empty for a benchmark made before there was such a text.
fn running_blender(experiment: &Path) -> Result<String> {
    let file = experiment.join(FROZEN);
    match std::fs::read_to_string(&file) {
        Ok(text) => Ok(format!("\n---\n\n{text}")),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(String::new()),
        Err(e) => Err(at(&file)(e)),
    }
}

/// The whole prompt: it depends on the benchmark only, never on the version.
pub fn build(experiment: &Experiment, blender: &Path) -> Result<String> {
    let (case, case_dir) = (&experiment.case, &experiment.case_dir);
    let folder = case_dir.parent().unwrap_or(case_dir);
    let task = case_dir.join("prompt.md");
    let task = std::fs::read_to_string(&task).map_err(at(&task))?;
    Ok(format!(
        "{task}\n\n---\n\n{references}\n\n\
         Deliver both, in this folder:\n\
         - out/model.blend\n\
         - out/model.glb (the same model as binary glTF)\n\
         The front of the model faces -Y, it stands on z = 0, and all textures are packed into the files.\n\n\
         Rules:\n\
         - Use Blender headless only, never with a window. It is at \"{blender}\", also in $BLENDER_EXE.\n\
         - Stay inside this folder: read and write nothing outside it. Running Blender is fine.\n\
         - Nobody will answer you. Where something is open, choose yourself and go on; never stop to ask.\n\
         - You have {minutes} minutes. The work is cut off at that time and then counts as failed.\n{running}",
        task = task.trim_end(),
        references = references(case, case_dir)?.trim_end(),
        blender = blender.display(),
        minutes = case.minutes,
        running = running_blender(folder)?,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frontmatter_is_removed() {
        assert_eq!(
            without_frontmatter("---\r\ndescription: x\r\n---\r\n\r\nYou are --- here.\r\n"),
            "You are --- here.\r\n"
        );
        assert_eq!(without_frontmatter("Text\n---\nmore"), "Text\n---\nmore");
        assert_eq!(
            without_frontmatter("---\nnever closed"),
            "---\nnever closed"
        );
    }
}
