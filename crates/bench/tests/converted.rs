//! `blender/convert.py` with the real Blender, of `BLENDER_EXE` or of its usual place.

use std::env;
use std::fs;
use std::path::Path;
use std::process::{self, Command};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use bench::{Converter, Pace, Snapshots, Want};
use serde_json::Value;

#[test]
#[ignore = "it needs Blender"]
fn a_conversion_keeps_the_model_and_leaves_the_rest_out() {
    let root = env::temp_dir().join(format!("bench-converted-{}", process::id()));
    let _ = fs::remove_dir_all(&root);
    let (work, marker) = (root.join("work"), root.join("ran"));
    fs::create_dir_all(work.join("out")).unwrap();
    let here = Path::new(env!("CARGO_MANIFEST_DIR"));
    let made = Command::new(bench::blender())
        .args(["-b", "--factory-startup", "--python-exit-code", "1", "-P"])
        .arg(here.join("tests/converted_scene.py"))
        .arg("--")
        .args([&work, &marker])
        .output()
        .unwrap();
    assert!(
        made.status.success(),
        "{}",
        String::from_utf8_lossy(&made.stderr)
    );
    let blend = work.join("out/model.blend");
    let data = fs::metadata(&blend).unwrap();

    let snapshots = Snapshots::new(&root.join("copies")).unwrap();
    let converter = Converter::new(bench::blender(), Arc::new(snapshots), Pace::default());
    converter.allow(true);
    let key = (work.clone(), None);
    let want = Want {
        folder: work.clone(),
        blend,
        stamp: (data.modified().unwrap(), data.len()),
        shown: None,
    };
    converter.want(&key, Some(want), None);
    let end = Instant::now() + Duration::from_secs(120);
    let glb = loop {
        if let Some((_, glb)) = converter.take(&key) {
            break glb;
        }
        assert!(Instant::now() < end, "there is no model");
        thread::sleep(Duration::from_millis(100));
    };
    converter.close();
    if let Some(keep) = env::var_os("BB_CONVERTED") {
        fs::write(keep, &glb).unwrap();
    }

    let length = u32::from_le_bytes(glb[12..16].try_into().unwrap()) as usize;
    let json: Value = serde_json::from_slice(&glb[20..20 + length]).unwrap();
    let list = |name: &str| json[name].as_array().cloned().unwrap_or_default();
    let nodes = list("nodes");
    // The exporter adds a number to a name that the file has already.
    let bare = |node: &Value| {
        let name = node["name"].as_str().unwrap();
        name.split('.').next().unwrap().to_owned()
    };
    let mut names: Vec<_> = nodes.iter().map(&bare).collect();
    names.sort();
    let kept = [
        "Badge", "Body", "Buttons", "Head", "Mirrored", "Stand", "Studs", "Studs", "Studs",
        "Studs", "Tray", "Twin",
    ];
    assert_eq!(names, kept);

    // The shape of what a node shows: its points and its first material.
    let shape = |name: &str| {
        let node = nodes.iter().find(|n| bare(n) == name).unwrap();
        let mesh = &json["meshes"][node["mesh"].as_u64().unwrap() as usize];
        let primitive = &mesh["primitives"][0];
        let position = &primitive["attributes"]["POSITION"];
        let points = &json["accessors"][position.as_u64().unwrap() as usize];
        let material = primitive["material"].as_u64();
        let material = material.map(|m| json["materials"][m as usize].clone());
        (points.clone(), material)
    };
    // The array, on both of the linked duplicates.
    let (buttons, red) = shape("Buttons");
    assert_eq!(buttons["count"], 3 * 24);
    assert_eq!(shape("Twin").0["count"], 3 * 24);
    let colour = &red.unwrap()["pbrMetallicRoughness"]["baseColorFactor"];
    assert!(colour[0].as_f64().unwrap() > 0.7, "{colour}");
    assert!(colour[1].as_f64().unwrap() < 0.1, "{colour}");
    // The shape key, with glTF's up being Y.
    let head = shape("Head").0;
    let height = head["max"][1].as_f64().unwrap() - head["min"][1].as_f64().unwrap();
    assert!((height - 2.0).abs() < 0.01, "{head}");
    // The texture beside the file, by its relative path.
    let textured = shape("Body").1.unwrap();
    assert!(textured["pbrMetallicRoughness"]["baseColorTexture"].is_object());
    assert_eq!(list("images").len(), 1);
    assert!(list("cameras").is_empty() && list("animations").is_empty());
    assert!(!marker.exists(), "a script of the .blend ran");

    // What is opened for it: nothing outside the work folder, not even to be refused.
    let (room, noted) = (root.join("recorded"), root.join("opened.txt"));
    fs::create_dir_all(&room).unwrap();
    let copy = room.join("copy.blend");
    fs::copy(work.join("out/model.blend"), &copy).unwrap();
    let recorded = Command::new(bench::blender())
        .args(["-b", "--factory-startup", "--python-exit-code", "1", "-P"])
        .arg(here.join("tests/converted_opens.py"))
        .arg("--")
        .arg(here.join("../../blender/convert.py"))
        .args([&noted, &copy, &room.join("out.glb")])
        .args([&work.join("out"), &work])
        .output()
        .unwrap();
    assert!(
        recorded.status.success(),
        "{}",
        String::from_utf8_lossy(&recorded.stderr)
    );
    let opened = fs::read_to_string(&noted).unwrap().to_lowercase();
    let beyond = |path: &str| {
        path.contains("\\outside")
            || path.contains("\\linked\\")
            || path.contains("secret.png")
            || path.starts_with("q:")
            || path.contains("no-such-share")
    };
    let wrong: Vec<_> = opened.lines().filter(|path| beyond(path)).collect();
    assert!(wrong.is_empty(), "{wrong:#?}");
    // It does see what is opened: the texture, and the junction as itself.
    for end in ["\\work\\out\\textures\\skin.png", "\\work\\out\\linked"] {
        assert!(opened.lines().any(|path| path.ends_with(end)), "{end}");
    }
    fs::remove_dir_all(&root).unwrap();
}
