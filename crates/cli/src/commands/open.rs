//! Opens the window for the owner.

use bench::{Result, Store};
use serde_json::json;

use super::experiment;
use crate::Output;
use crate::args::Args;
use crate::blind;
use crate::report;

pub fn open(args: Args) -> Result<Output> {
    let id = args.optional_word()?;
    let screen = args.get("screen")?;
    if let Some(screen) = screen
        && !["runs", "compare", "ranking", "rank", "averages"].contains(&screen)
    {
        return Err("--screen is runs, compare, ranking or rank".into());
    }
    let store = Store::find()?;
    let mut arguments = vec!["--window"];
    if let Some(id) = id {
        experiment(&store, id).map_err(|e| blind::error(&store, id, e))?;
        arguments.extend(["--benchmark", id]);
    }
    if let Some(screen) = screen {
        arguments.extend(["--screen", screen]);
    }
    let exe = std::env::current_exe()
        .map_err(|e| format!("where is this program: {e}"))?
        .with_file_name("blender-bench.exe");
    if !exe.is_file() {
        return Err(format!(
            "{} is not there: tools/build.ps1 builds it",
            exe.display()
        ));
    }
    let root = store.root().to_string_lossy();
    let pid = bench::launch(&exe, &arguments, &[("BLENDER_BENCH_ROOT", &root)])?;
    Ok(Output::Json(json!({
        "exe": report::path(&exe),
        "arguments": arguments,
        "pid": pid,
    })))
}
