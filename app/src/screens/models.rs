//! The rows of a picker of a model, for a version and for a reviewer: the models of each provider under its name.

use bench::{MODELS, OfferedModel};

use crate::ui::MenuRow;
use crate::words;

/// `None` is the name over the models of the next provider.
fn listed() -> Vec<Option<&'static OfferedModel>> {
    let mut rows = Vec::new();
    let mut before = None;
    for model in &MODELS {
        if before.replace(model.provider) != Some(model.provider) {
            rows.push(None);
        }
        rows.push(Some(model));
    }
    rows
}

/// `checked`: the id of the chosen one.
pub fn rows(checked: Option<&str>) -> Vec<MenuRow> {
    let listed = listed();
    let row = |(i, model): (usize, &Option<&OfferedModel>)| match model {
        Some(model) => MenuRow {
            text: model.title.into(),
            checked: checked == Some(model.id),
            ..MenuRow::default()
        },
        None => MenuRow {
            text: listed[i + 1]
                .map_or("", |m| words::maker(m.provider))
                .into(),
            heading: true,
            ..MenuRow::default()
        },
    };
    listed.iter().enumerate().map(row).collect()
}

/// The model on this row; none on a name and after the last one.
pub fn at(row: i32) -> Option<&'static OfferedModel> {
    listed().get(usize::try_from(row).ok()?).copied().flatten()
}
