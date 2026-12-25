//! What a build that is at work does now, read from its logs alone: nothing here opens its work folder or asks the
//! agent.

use std::path::PathBuf;

use crate::Run;

/// One thing an agent does. No words of the model and no names of files: they could tell a blind ranker which result
/// is whose.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Step {
    /// The program runs and the model has not answered yet.
    Starting,
    /// No tool is at work.
    Thinking,
    Reading,
    /// Writes or changes a file.
    Writing,
    /// A command that runs Blender.
    Blender,
    /// Any other command.
    Command,
    /// Looks at a picture: a reference or a render of its own.
    Looking,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Activity {
    pub now: Step,
    /// The tool calls that ended, of all parts of the build, the oldest first. Never `Starting` or `Thinking`.
    pub steps: Vec<Step>,
    /// Unix seconds of the last write to the log.
    pub heard: Option<u64>,
}

/// Follows the logs of one build. Each look reads only what is new.
pub struct Follower {
    _dir: PathBuf,
}

impl Follower {
    /// `model` is that of the run's version.
    pub fn new(run: &Run, _model: &str) -> Self {
        Self {
            _dir: run.dir.clone(),
        }
    }

    pub fn look(&mut self) -> Activity {
        Activity {
            now: Step::Starting,
            steps: Vec::new(),
            heard: None,
        }
    }
}
