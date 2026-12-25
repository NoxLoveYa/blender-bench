//! Cases, versions, commits of the skills, and the limit of the PC.

use std::path::PathBuf;

use bench::{NewCase, Result, Skills, Store, Version, View};
use serde_json::{Value, json};

use crate::Output;
use crate::args::Args;
use crate::report;

pub fn cases(args: Args) -> Result<Output> {
    args.none()?;
    let store = Store::find()?;
    let cases: Vec<Value> = store
        .cases()?
        .iter()
        .map(|case| report::case(case, &store.root().join("cases").join(&case.id)))
        .collect();
    Ok(Output::Json(
        json!({ "root": report::path(store.root()), "cases": cases }),
    ))
}

/// `name:yaw:pitch`, and after another `:` the picture, which may have a `:` of its own (`C:\...`).
fn view(text: &str) -> Result<View> {
    let wrong = || format!("--view \"{text}\" is not name:yaw:pitch[:picture]");
    let mut parts = text.splitn(4, ':');
    let (Some(name), Some(yaw), Some(pitch)) = (parts.next(), parts.next(), parts.next()) else {
        return Err(wrong());
    };
    let angle = |text: &str| {
        text.parse::<f32>()
            .ok()
            .filter(|a| a.is_finite())
            .ok_or_else(wrong)
    };
    let (yaw, pitch) = (angle(yaw)?, angle(pitch)?);
    if !(-90.0..=90.0).contains(&pitch) {
        return Err(format!("--view \"{text}\": the pitch is -90 to 90"));
    }
    let reference = parts.next().map(PathBuf::from);
    if let Some(picture) = &reference {
        // `compare` puts it next to the results.
        image::open(picture).map_err(|e| {
            format!(
                "{}: not a png or jpeg picture that reads: {e}",
                picture.display()
            )
        })?;
    }
    Ok(View {
        name: name.into(),
        yaw,
        pitch,
        reference,
    })
}

pub fn add_case(args: Args) -> Result<Output> {
    let id = args.word("the id of the case")?;
    let new = NewCase {
        id: id.into(),
        title: args.need("title")?.into(),
        minutes: args.number("minutes")?.ok_or("--minutes is missing")?,
        prompt: args.need("prompt")?.into(),
        views: args
            .all("view")
            .into_iter()
            .map(view)
            .collect::<Result<_>>()?,
        refs: args.all("ref").into_iter().map(PathBuf::from).collect(),
    };
    let store = Store::find()?;
    let case = store.add_case(&new)?;
    let folder = store.root().join("cases").join(&case.id);
    Ok(Output::Json(
        json!({ "case": report::case(&case, &folder) }),
    ))
}

fn version_with_file(store: &Store, version: &Version) -> Value {
    let mut value = report::version(version);
    value["file"] = json!(report::path(
        &store
            .root()
            .join("versions")
            .join(format!("{}.json", version.id))
    ));
    value
}

pub fn versions(args: Args) -> Result<Output> {
    args.none()?;
    let store = Store::find()?;
    let versions: Vec<Value> = store
        .versions()?
        .iter()
        .map(|v| version_with_file(&store, v))
        .collect();
    Ok(Output::Json(json!({ "versions": versions })))
}

pub fn add_version(args: Args) -> Result<Output> {
    let version = Version {
        id: args.word("the id of the version")?.into(),
        title: args.need("title")?.into(),
        model: args.need("model")?.into(),
        effort: args.need("effort")?.into(),
        skills: match args.need("skills")? {
            "none" => Skills::None,
            "working-copy" => Skills::WorkingCopy,
            commit => Skills::Commit(commit.into()),
        },
    };
    let store = Store::find()?;
    store.add_version(&version)?;
    Ok(Output::Json(
        json!({ "version": version_with_file(&store, &version) }),
    ))
}

/// The models to offer for a version or a reviewer.
pub fn models(args: Args) -> Result<Output> {
    args.none()?;
    let models: Vec<Value> = bench::MODELS
        .iter()
        .map(|model| {
            json!({
                "id": model.id,
                "title": model.title,
                "provider": model.provider.program(),
                "account": model.provider.account(),
                "efforts": bench::EFFORTS,
            })
        })
        .collect();
    Ok(Output::Json(json!({ "models": models })))
}

pub fn commits(args: Args) -> Result<Output> {
    args.none()?;
    let limit = args.number("limit")?.unwrap_or(20);
    let repo = bench::skills_repo()?;
    let commits: Vec<Value> = bench::skill_commits(&repo, limit)?
        .iter()
        .map(|c| json!({ "hash": c.hash, "date": c.date, "subject": c.subject }))
        .collect();
    Ok(Output::Json(
        json!({ "repo": report::path(&repo), "commits": commits }),
    ))
}

pub fn limit(args: Args) -> Result<Output> {
    if let Some(text) = args.optional_word()? {
        let limit = text
            .parse()
            .map_err(|_| format!("the limit is 1 to {}", bench::MOST_PLACES))?;
        bench::set_limit(limit)?;
    }
    Ok(Output::Json(json!({
        "limit": bench::limit(),
        "in_use": bench::jobs_at_work()?,
        "default": bench::DEFAULT_LIMIT,
        "most": bench::MOST_PLACES,
    })))
}
