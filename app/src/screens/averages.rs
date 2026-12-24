//! The averages of every version.

use slint::{ComponentHandle as _, ModelRc};

use crate::App;
use crate::figures::averages;
use crate::ui::{AverageRow, VersionTable};
use crate::words::{duration, money, number, version_then};

/// Where there is no number.
const NONE: &str = "–";

pub fn draw(app: &App) {
    let rows = app.data(|data| {
        let Some(experiment) = data.opened() else {
            return Vec::new();
        };
        let row = |of: &bench::Version| {
            let averages = averages(experiment, &of.id);
            let text = |value: Option<f64>, say: fn(f64) -> String| value.map_or(NONE.into(), say);
            // With one build there is nothing between.
            let range = averages.time.filter(|t| t.fastest < t.slowest);
            AverageRow {
                name: of.title.as_str().into(),
                line: version_then(of).into(),
                done: averages.done.to_string().into(),
                failed: averages.failed.to_string().into(),
                time: text(averages.time.map(|t| t.average), duration).into(),
                range: range
                    .map(|t| format!("{} to {}", duration(t.fastest), duration(t.slowest)))
                    .unwrap_or_default()
                    .into(),
                cost: text(averages.cost, money).into(),
                triangles: text(averages.triangles, number).into(),
            }
        };
        experiment.versions.iter().map(row).collect()
    });
    app.window()
        .global::<VersionTable>()
        .set_rows(ModelRc::from(rows.as_slice()));
}
