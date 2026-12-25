use std::fmt;

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Problem {
    /// The file is not there, or cannot be read now.
    Unreadable,
    /// Damaged, not complete, or no model at all.
    Broken,
    /// Whole, but it needs something that the viewer does not know.
    Unsupported,
    /// It refers to other files. None of them was opened.
    External,
    /// It does not fit into the memory that the viewer may use.
    TooLarge,
    /// There is no graphics card to draw with, or it was lost.
    Graphics,
}

/// Its text is for the user and tells nothing of the file, so that it can stand in a blind ranking.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Error {
    pub problem: Problem,
    detail: String,
}

impl Error {
    /// Also for what stands in for a `Viewer`, such as in a test.
    pub fn new(problem: Problem, detail: impl ToString) -> Self {
        Self {
            problem,
            detail: detail.to_string(),
        }
    }

    /// What went wrong, for a developer. It can hold words of the file: never show it in a blind ranking.
    pub fn detail(&self) -> &str {
        &self.detail
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self.problem {
            Problem::Unreadable => "The model cannot be read.",
            Problem::Broken => "The model is damaged or not complete.",
            Problem::Unsupported => "The model needs something that this viewer does not know.",
            Problem::External => "The model refers to other files, which are not opened.",
            Problem::TooLarge => "The model is too large for this viewer.",
            Problem::Graphics => "The graphics card cannot draw now.",
        })
    }
}

impl std::error::Error for Error {}

pub(crate) fn broken(detail: impl ToString) -> Error {
    Error::new(Problem::Broken, detail)
}

pub(crate) fn too_large(detail: impl ToString) -> Error {
    Error::new(Problem::TooLarge, detail)
}

pub(crate) fn graphics(detail: impl ToString) -> Error {
    Error::new(Problem::Graphics, detail)
}
