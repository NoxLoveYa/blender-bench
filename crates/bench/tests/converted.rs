//! `blender/convert.py` with the real Blender, of `BLENDER_EXE` or of its usual place.

use std::env;
use std::fs::{self, File};
use std::path::Path;
use std::process::{self, Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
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

    // What is opened for it: the script opens nothing of the build, and the app nothing outside its work folder.
    let (room, noted) = (root.join("recorded"), root.join("opened.txt"));
    fs::create_dir_all(&room).unwrap();
    let copy = room.join("copy.blend");
    fs::copy(work.join("out/model.blend"), &copy).unwrap();
    let said = root.join("said.txt");
    let mut recorded = Command::new(bench::blender())
        .args(["-b", "--factory-startup", "--python-exit-code", "1", "-P"])
        .arg(here.join("tests/converted_opens.py"))
        .arg("--")
        .arg(here.join("../../blender/convert.py"))
        .args([&noted, &copy, &room.join("out.glb")])
        .args([&work.join("out"), &work])
        .stdout(Stdio::null())
        .stderr(File::create(&said).unwrap())
        .spawn()
        .unwrap();
    let (mut tried, mut answered) = (Vec::new(), false);
    let end = Instant::now() + Duration::from_secs(120);
    let status = loop {
        let status = recorded.try_wait().unwrap();
        let stop = AtomicBool::new(false);
        answered = answered
            || bench::answer_textures(&work, &room, &stop, &mut |path, real| {
                tried.push((path.to_string_lossy().to_lowercase(), real));
            });
        if let Some(status) = status {
            break status;
        }
        if Instant::now() > end {
            recorded.kill().unwrap();
        }
        thread::sleep(Duration::from_millis(20));
    };
    assert!(status.success(), "{}", fs::read_to_string(&said).unwrap());

    let below = work.to_string_lossy().to_lowercase() + "\\";
    let script = fs::read_to_string(&noted).unwrap().to_lowercase();
    let of_build: Vec<_> = script.lines().filter(|p| p.starts_with(&below)).collect();
    assert!(of_build.is_empty(), "{of_build:#?}");
    // It does see what the script opens: what it asks with.
    assert!(script.lines().any(|p| p.ends_with("\\wanted.json.part")));

    // The app: only below the work folder, the texture and nothing through the junction, nor the junction itself.
    let wrong: Vec<_> = tried
        .iter()
        .filter(|(p, _)| !p.starts_with(&below))
        .collect();
    assert!(wrong.is_empty(), "{wrong:#?}");
    let found = |end: &str| {
        let found = tried.iter().find(|(path, _)| path.ends_with(end));
        found
            .unwrap_or_else(|| panic!("{end}: {tried:#?}"))
            .1
            .clone()
    };
    let skin = found("\\out\\textures\\skin.png").unwrap();
    assert!(skin.ends_with("\\work\\out\\textures\\skin.png"), "{skin}");
    assert_eq!(found("\\out\\linked\\secret.png"), None);
    assert_eq!(found("\\out\\linked"), None);
    let outside = |real: &str| real.contains("\\outside") || real.contains("secret.png");
    let mut opened = tried.iter().filter_map(|(_, real)| real.as_deref());
    assert!(!opened.any(outside), "{tried:#?}");
    fs::remove_dir_all(&root).unwrap();
}
