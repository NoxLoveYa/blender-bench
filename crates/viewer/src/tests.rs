//! Files that are broken, half-written or made to harm, that a file is let go, what changed in an update and how it ends.

use std::fs;
use std::io::Cursor;
use std::path::Path;
use std::sync::{Arc, mpsc};
use std::time::Duration;

use serde_json::{Value, json};

use crate::error::{Error, Problem, Result};
use crate::glb::Glb;
use crate::gpu::Gpu;
use crate::load::Limits;
use crate::material::{Surface, surfaces};
use crate::morph::Morph;
use crate::texture::{self, Kind};
use crate::{Camera, Event, Outline, View, Viewer, load, scene};

/// One triangle with a picture of two pixels, as JSON and its numbers.
fn triangle() -> (Value, Vec<u8>) {
    let mut binary = Vec::new();
    for value in [0.0f32, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.5] {
        binary.extend(value.to_le_bytes());
    }
    for value in [0.0f32, 0.0, 1.0, 0.0, 0.0, 1.0] {
        binary.extend(value.to_le_bytes());
    }
    binary.extend([0, 1, 2, 0]);
    let mut png = Cursor::new(Vec::new());
    image::RgbaImage::from_pixel(2, 1, image::Rgba([200, 30, 30, 255]))
        .write_to(&mut png, image::ImageFormat::Png)
        .unwrap();
    let png = png.into_inner();
    let map = json!({ "index": 0 });
    let model = json!({
        "asset": { "version": "2.0" },
        "extensionsUsed": ["NOBODY_knows_this"],
        "scenes": [{ "nodes": [0] }],
        "nodes": [{ "mesh": 0, "children": [1] }, { "scale": [2, 2, 2] }],
        "meshes": [{ "primitives": [{
            "attributes": { "POSITION": 0, "TEXCOORD_0": 1 }, "indices": 2, "material": 0,
        }] }],
        "materials": [{
            "extensions": { "NOBODY_knows_this": { "a": 1 } },
            "normalTexture": map,
            "pbrMetallicRoughness": { "baseColorTexture": map },
        }],
        "textures": [{ "source": 0 }],
        "images": [{ "bufferView": 3, "mimeType": "image/png" }],
        "accessors": [
            { "bufferView": 0, "componentType": 5126, "count": 3, "type": "VEC3" },
            { "bufferView": 1, "componentType": 5126, "count": 3, "type": "VEC2" },
            { "bufferView": 2, "componentType": 5121, "count": 3, "type": "SCALAR" },
        ],
        "bufferViews": [
            { "buffer": 0, "byteOffset": 0, "byteLength": 36 },
            { "buffer": 0, "byteOffset": 36, "byteLength": 24 },
            { "buffer": 0, "byteOffset": 60, "byteLength": 3 },
            { "buffer": 0, "byteOffset": 64, "byteLength": png.len() },
        ],
        "buffers": [{ "byteLength": 64 + png.len() }],
    });
    binary.extend(png);
    (model, binary)
}

fn glb(model: &Value, binary: &[u8]) -> Vec<u8> {
    let mut text = model.to_string().into_bytes();
    text.resize(text.len().next_multiple_of(4), b' ');
    let mut binary = binary.to_vec();
    binary.resize(binary.len().next_multiple_of(4), 0);
    let mut bytes = b"glTF".to_vec();
    let word = |bytes: &mut Vec<u8>, value: usize| bytes.extend((value as u32).to_le_bytes());
    word(&mut bytes, 2);
    word(&mut bytes, 28 + text.len() + binary.len());
    word(&mut bytes, text.len());
    bytes.extend(b"JSON");
    bytes.extend(&text);
    word(&mut bytes, binary.len());
    bytes.extend(b"BIN\0");
    bytes.extend(&binary);
    bytes
}

/// All that is done with a file before the graphics card gets it.
fn read(bytes: &[u8]) -> Result<Vec<Surface>> {
    let glb = Glb::read(bytes)?;
    let surfaces = surfaces(&glb)?;
    scene::build(&glb, &surfaces, &|| false)?;
    // One that does not unpack is left out, so only that nothing panics matters.
    for picture in surfaces.iter().flat_map(|s| &s.pictures).flatten() {
        let _ = glb
            .image(picture.image)
            .and_then(|bytes| texture::levels(bytes, Kind::Color, 256, &|| false));
    }
    Ok(surfaces)
}

/// What becomes of the triangle when this place in it holds another value.
fn with(place: &str, value: Value) -> Result<Vec<Surface>> {
    let (mut model, binary) = triangle();
    let (parent, name) = place.rsplit_once('/').unwrap();
    match model.pointer_mut(parent).unwrap() {
        Value::Array(list) => list[name.parse::<usize>().unwrap()] = value,
        Value::Object(map) => drop(map.insert(name.into(), value)),
        other => panic!("{place} is in {other}"),
    }
    read(&glb(&model, &binary))
}

fn problem(result: Result<Vec<Surface>>) -> Option<Problem> {
    result.err().map(|error| error.problem)
}

#[test]
fn a_file_that_is_not_whole_is_an_error() {
    let (model, binary) = triangle();
    let bytes = glb(&model, &binary);
    read(&bytes).unwrap();
    for length in 0..bytes.len() {
        assert_eq!(problem(read(&bytes[..length])), Some(Problem::Broken));
    }
}

/// Every byte of it is wrong once, in three ways. Some of these are whole models still: only a panic is a failure.
#[test]
fn a_damaged_file_does_not_end_the_program() {
    let (model, binary) = triangle();
    let mut bytes = glb(&model, &binary);
    for at in 0..bytes.len() {
        let right = bytes[at];
        for wrong in [0, 0xFF, right ^ 1, b'9'] {
            bytes[at] = wrong;
            let _ = read(&bytes);
        }
        bytes[at] = right;
    }
}

#[test]
fn a_file_cannot_reach_out_of_itself_or_ask_for_endless_memory() {
    let most = json!(u64::MAX);
    let broken = [
        ("/accessors/0/count", json!(4)),
        ("/accessors/0/byteOffset", most.clone()),
        ("/accessors/0/componentType", json!(7)),
        ("/accessors/0/type", json!("VEC9")),
        ("/accessors/2/count", json!(-1)),
        ("/bufferViews/0/byteOffset", most.clone()),
        ("/bufferViews/0/byteLength", json!(1u64 << 40)),
        ("/bufferViews/0/buffer", json!(1)),
        ("/bufferViews/0/byteStride", json!(0)),
        ("/meshes/0/primitives/0/material", json!(5)),
        ("/meshes/0/primitives/0/indices", json!(99)),
        ("/scenes/0/nodes", json!([0, 0])),
        ("/scenes/0/nodes", json!([7])),
        ("/nodes/1/children", json!([0])),
        ("/nodes/1/children", json!([1])),
        ("/nodes/0/translation", json!([1e38, 1e38, 1e38])),
        ("/nodes/0/scale", json!([0, 0, 0])),
        ("/nodes", json!([])),
    ];
    for (place, value) in broken {
        let found = problem(with(place, value.clone()));
        assert_eq!(found, Some(Problem::Broken), "{place} is {value}");
    }
    // A vertex that is not there.
    let (model, mut binary) = triangle();
    binary[61] = 200;
    assert_eq!(problem(read(&glb(&model, &binary))), Some(Problem::Broken));

    // Zeros need no bytes in the file.
    let endless = |count: Value| json!({ "componentType": 5126, "count": count, "type": "VEC3" });
    for count in [json!(1u64 << 33), most] {
        let found = problem(with("/accessors/0", endless(count)));
        assert_eq!(found, Some(Problem::TooLarge));
    }
    let many = with("/materials", json!(vec![json!({}); 100_000]));
    assert_eq!(problem(many), Some(Problem::TooLarge));
    let empty = json!({ "bufferView": 0, "componentType": 5126, "count": 0, "type": "VEC3" });
    assert_eq!(problem(with("/accessors/0", empty)), Some(Problem::Broken));

    let needs = with("/extensionsRequired", json!(["NOBODY_knows_this"]));
    assert_eq!(problem(needs), Some(Problem::Unsupported));
}

/// Each node walks its mesh: a small file can ask for endless visits of things that give no triangle.
#[test]
fn many_nodes_of_a_mesh_that_gives_nothing_are_refused_at_once() {
    const MANY: usize = 10_000;
    let nothing = json!({ "attributes": {}, "mode": 1 });
    // Morph targets of a primitive without a single vertex.
    let morphed = json!({ "attributes": { "POSITION": 0 }, "targets": vec![json!({}); MANY] });
    let meshes = [
        json!({ "primitives": vec![nothing; MANY] }),
        json!({ "primitives": [morphed], "weights": vec![1; MANY] }),
    ];
    let path = std::env::temp_dir().join(format!("viewer-visits-{}.glb", std::process::id()));
    for mesh in meshes {
        let model = json!({
            "asset": { "version": "2.0" },
            "scenes": [{ "nodes": (0..MANY).collect::<Vec<_>>() }],
            "nodes": vec![json!({ "mesh": 0 }); MANY],
            "meshes": [mesh],
            "accessors": [{ "componentType": 5126, "count": 0, "type": "VEC3" }],
        });
        let bytes = glb(&model, &[]);
        assert_eq!(problem(read(&bytes)), Some(Problem::TooLarge));
        fs::write(&path, bytes).unwrap();
        let measured = Outline::read(&path).err().map(|e| e.problem);
        assert_eq!(measured, Some(Problem::TooLarge));
    }
    fs::remove_file(&path).unwrap();
}

/// What makes the tangents recurses once for each triangle around a place, and looks through all triangles for each
/// that has no area: a stack that overflows ends the program.
#[test]
fn a_huge_fan_with_a_normal_map_does_not_end_the_program() {
    const AROUND: u32 = 200_000;
    let rim = (0..=AROUND).map(|i| {
        let (y, x) = (i as f32 / AROUND as f32 * 6.0).sin_cos();
        [x, y, 0.0]
    });
    // The middle, the rim, and a place that only triangles without area have.
    let places: Vec<[f32; 3]> = [[0.0; 3]]
        .into_iter()
        .chain(rim)
        .chain([[2.0; 3]])
        .collect();
    let count = places.len() as u32;
    let fan = (1..AROUND).flat_map(|i| [0, i, i + 1]);
    let flat = (0..AROUND / 2).flat_map(|_| [count - 1; 3]);
    let indices: Vec<u32> = fan.chain(flat).collect();
    let mut binary = Vec::new();
    let mut lengths = Vec::new();
    let mut add = |values: Vec<[u8; 4]>| {
        lengths.push(values.len() * 4);
        binary.extend(values.into_iter().flatten());
    };
    let floats = |values: Vec<f32>| values.into_iter().map(f32::to_le_bytes).collect();
    add(floats(places.iter().flatten().copied().collect()));
    add(floats(
        places.iter().flat_map(|_| [0.0, 0.0, 1.0]).collect(),
    ));
    add(floats(places.iter().flat_map(|p| [p[0], p[1]]).collect()));
    add(indices.iter().map(|i| i.to_le_bytes()).collect());
    let mut offset = 0;
    let views: Vec<Value> = lengths
        .iter()
        .map(|&length| {
            let view = json!({ "buffer": 0, "byteOffset": offset, "byteLength": length });
            offset += length;
            view
        })
        .collect();
    let of = |view: usize, kind: u32, count: u32, shape: &str| json!({ "bufferView": view, "componentType": kind, "count": count, "type": shape });
    let model = json!({
        "asset": { "version": "2.0" },
        "nodes": [{ "mesh": 0 }],
        "meshes": [{ "primitives": [{
            "attributes": { "POSITION": 0, "NORMAL": 1, "TEXCOORD_0": 2 },
            "indices": 3, "material": 0,
        }] }],
        "materials": [{ "normalTexture": { "index": 0 } }],
        "textures": [{ "source": 0 }],
        "images": [{ "bufferView": 0 }],
        "accessors": [
            of(0, 5126, count, "VEC3"),
            of(1, 5126, count, "VEC3"),
            of(2, 5126, count, "VEC2"),
            of(3, 5125, indices.len() as u32, "SCALAR"),
        ],
        "bufferViews": views,
    });
    read(&glb(&model, &binary)).unwrap();
}

/// A picture of a few bytes that says it is 60000 pixels wide.
#[test]
fn a_huge_picture_is_not_unpacked() {
    let (mut model, binary) = triangle();
    let mut binary = binary[..64].to_vec();
    let mut head = b"IHDR\0\0\xEA\x60\0\0\xEA\x60\x08\x06\0\0\0".to_vec();
    head.extend(checksum(&head).to_be_bytes());
    binary.extend(b"\x89PNG\r\n\x1a\n\0\0\0\x0D");
    binary.extend(head);
    binary.extend(b"\0\0\0\0IDAT\x35\xAF\x06\x1E");
    model["bufferViews"][3]["byteLength"] = json!(binary.len() - 64);
    let bytes = glb(&model, &binary);
    let file = Glb::read(&bytes).unwrap();
    let size = texture::dimensions(file.image(0).unwrap());
    assert_eq!(size.err().map(|e| e.problem), Some(Problem::TooLarge));
    assert!(planned(&bytes, usize::MAX).unwrap().is_empty());
}

/// The textures that would be made with so much memory on the card.
fn planned(bytes: &[u8], share: usize) -> Result<load::Plans> {
    let glb = Glb::read(bytes)?;
    let surfaces = surfaces(&glb)?;
    let scene = scene::build(&glb, &surfaces, &|| false)?;
    let limits = load::Limits { cap: 4096, share };
    Ok(load::plan(&glb, &surfaces, &scene, limits)?.0)
}

#[test]
fn textures_that_do_not_fit_are_left_out_rather_than_the_model() {
    let (model, binary) = triangle();
    let bytes = glb(&model, &binary);
    assert_eq!(planned(&bytes, usize::MAX).unwrap().len(), 2);
    // Room for the three corners and no more.
    let glb = Glb::read(&bytes).unwrap();
    let mesh = scene::build(&glb, &surfaces(&glb).unwrap(), &|| false).unwrap();
    let mesh = size_of_val(&mesh.vertices[..]) + size_of_val(&mesh.indices[..]);
    assert!(planned(&bytes, mesh).unwrap().is_empty());
    let none = planned(&bytes, mesh - 1);
    assert_eq!(none.err().map(|e| e.problem), Some(Problem::TooLarge));
}

/// A texture that is missing, damaged, of another kind or in another file, and what becomes of each.
fn unusable() -> Vec<(&'static str, Vec<u8>)> {
    let changed = |change: &dyn Fn(&mut Value, &mut Vec<u8>)| {
        let (mut model, mut binary) = triangle();
        change(&mut model, &mut binary);
        glb(&model, &binary)
    };
    vec![
        (
            "no texture",
            changed(&|model, _| model["textures"] = json!([])),
        ),
        (
            "no picture",
            changed(&|model, _| model["textures"][0]["source"] = json!(7)),
        ),
        (
            "cut in its head",
            changed(&|model, _| model["bufferViews"][3]["byteLength"] = json!(9)),
        ),
        (
            "damaged further on",
            changed(&|_, binary| {
                let data = binary.windows(4).position(|w| w == b"IDAT").unwrap();
                binary[data + 4..data + 8].fill(0xFF);
            }),
        ),
        ("another kind", changed(&|_, binary| binary[64] = b'G')),
        (
            "another file",
            changed(&|model, _| model["images"][0] = json!({ "uri": "../secret.png" })),
        ),
    ]
}

#[test]
fn a_model_whose_textures_cannot_be_used_still_shows() {
    let folder = std::env::temp_dir().join(format!("viewer-bare-{}", std::process::id()));
    fs::create_dir_all(&folder).unwrap();
    let (tell, told) = mpsc::channel();
    let viewer = Viewer::start(move |event| {
        let _ = tell.send(event);
    });
    let cases = unusable();
    let views = cases.iter().zip(1..).map(|((name, bytes), id)| {
        read(bytes).unwrap_or_else(|e| panic!("{name}: {}", e.detail()));
        let model = folder.join(format!("{id}.glb"));
        fs::write(&model, bytes).unwrap();
        View {
            id,
            model,
            width: 64,
            height: 48,
            camera: Camera::default(),
            pitches: Vec::new(),
            update: None,
        }
    });
    viewer.show(views.collect());
    for _ in &cases {
        match told.recv_timeout(Duration::from_secs(60)).unwrap() {
            Event::Drawn(_) => {}
            Event::Failed { model, error } => panic!("{model:?}: {}", error.detail()),
            Event::Lost(error) => {
                println!("skipped, no graphics card: {}", error.detail());
                break;
            }
        }
    }
    drop(viewer);
    fs::remove_dir_all(&folder).unwrap();
}

/// Where a texture knew the colour, the metal or the glow, what is left looks plain.
#[test]
fn a_material_without_its_texture_looks_plain() {
    let (mut model, binary) = triangle();
    let lost = json!({ "index": 5 });
    model["materials"] = json!([
        {
            "emissiveFactor": [1, 1, 1],
            "emissiveTexture": lost,
            "pbrMetallicRoughness": {
                "baseColorTexture": lost,
                "metallicRoughnessTexture": lost,
            },
        },
        {
            "pbrMetallicRoughness": { "baseColorFactor": [1, 0, 0, 1], "baseColorTexture": lost },
        },
    ]);
    let surfaces = read(&glb(&model, &binary)).unwrap();
    assert!(surfaces[0].pictures.iter().all(Option::is_none));
    let grey = crate::material::LIGHT_GREY;
    assert_eq!(
        surfaces[0].plain(),
        ([grey, grey, grey, 1.0], [0.0; 3], 0.0)
    );
    assert_eq!(surfaces[1].plain().0, [1.0, 0.0, 0.0, 1.0]);
}

/// CRC-32, as a PNG has it.
fn checksum(bytes: &[u8]) -> u32 {
    !bytes.iter().fold(!0, |sum, &byte| {
        (0..8).fold(sum ^ u32::from(byte), |sum, _| {
            (sum >> 1) ^ (0xEDB8_8320 * (sum & 1))
        })
    })
}

#[test]
fn other_files_are_refused() {
    let uris = [
        "secret.bin",
        "../../secret.png",
        "file:///C:/secret.png",
        "https://example.com/a.png",
    ];
    for uri in uris {
        let found = problem(with("/buffers/0", json!({ "uri": uri, "byteLength": 1 })));
        assert_eq!(found, Some(Problem::External), "{uri}");
        // A picture is left out instead, and no file is opened for it.
        let (mut model, binary) = triangle();
        model["images"][0] = json!({ "uri": uri });
        let bytes = glb(&model, &binary);
        let found = Glb::read(&bytes).unwrap().image(0).err();
        assert_eq!(found.map(|e| e.problem), Some(Problem::External), "{uri}");
    }
}

/// What the user reads tells nothing of the file: the ranking is blind.
#[test]
fn an_error_does_not_show_words_of_the_file() {
    let error: Error = with("/extensionsRequired", json!(["VENDOR_name"]))
        .err()
        .unwrap();
    assert!(!error.to_string().contains("VENDOR") && error.detail().contains("VENDOR_name"));
}

#[test]
fn a_file_can_be_removed_while_it_is_shown() {
    let folder = std::env::temp_dir().join(format!("viewer-test-{}", std::process::id()));
    fs::create_dir_all(&folder).unwrap();
    let (good, bad) = (folder.join("good.glb"), folder.join("bad.glb"));
    let (model, binary) = triangle();
    let bytes = glb(&model, &binary);
    fs::write(&good, &bytes).unwrap();
    fs::write(&bad, &bytes[..200]).unwrap();
    assert_eq!(load::read(&good, &|| false).unwrap(), bytes);

    let (tell, told) = mpsc::channel();
    let viewer = Viewer::start(move |event| {
        let _ = tell.send(event);
    });
    let view = |id, model: &Path| View {
        id,
        model: model.into(),
        width: 64,
        height: 48,
        camera: Camera::default(),
        pitches: Vec::new(),
        update: None,
    };
    viewer.show(vec![view(1, &bad), view(2, &good)]);
    for _ in 0..2 {
        match told.recv_timeout(Duration::from_secs(60)).unwrap() {
            Event::Drawn(drawn) => {
                assert_eq!((drawn.id, drawn.pixels.len()), (2, 64 * 48 * 4));
                assert!(drawn.pixels.chunks(4).any(|p| p[0] > p[1] + 40));
            }
            Event::Failed { model, error } => {
                assert_eq!((model, error.problem), (bad.clone(), Problem::Broken));
            }
            Event::Lost(error) => {
                println!("skipped, no graphics card: {}", error.detail());
                break;
            }
        }
    }
    fs::remove_dir_all(&folder).unwrap();
    // Also in the middle of being read, once it is forgotten.
    fs::create_dir_all(&folder).unwrap();
    fs::write(&good, &bytes).unwrap();
    viewer.forget(&folder);
    viewer.show(vec![view(3, &good)]);
    viewer.forget(&folder);
    fs::remove_dir_all(&folder).unwrap();
    assert!(!folder.exists());
}

#[test]
fn an_update_ends_on_the_newest_model_that_can_be_shown() {
    let folder = std::env::temp_dir().join(format!("viewer-update-{}", std::process::id()));
    fs::create_dir_all(&folder).unwrap();
    let [a, b, c, bad] = ["a", "b", "c", "bad"].map(|name| folder.join(name));
    let (model, mut binary) = triangle();
    for (path, height) in [(&a, 1.0f32), (&b, 0.4), (&c, 2.5)] {
        binary[28..32].copy_from_slice(&height.to_le_bytes());
        fs::write(path, glb(&model, &binary)).unwrap();
    }
    fs::write(&bad, b"glTF").unwrap();

    let (tell, told) = mpsc::channel();
    let viewer = Viewer::start(move |event| {
        let _ = tell.send(event);
    });
    let show = |model: &Path, update| {
        viewer.show(vec![View {
            id: 1,
            model: model.into(),
            width: 64,
            height: 48,
            camera: Camera::default(),
            pitches: Vec::new(),
            update,
        }]);
    };
    // The pictures and failures until the viewport is idle, which it has to be some time.
    let rest = || {
        let (mut pictures, mut newest, mut failed) = (Vec::new(), Vec::new(), Vec::new());
        let mut patience = Duration::from_secs(60);
        while let Ok(event) = told.recv_timeout(patience) {
            match event {
                Event::Drawn(drawn) => {
                    pictures.push(drawn.pixels);
                    newest.push(drawn.model);
                }
                Event::Failed { model, .. } => failed.push(model),
                Event::Lost(error) => {
                    println!("skipped, no graphics card: {}", error.detail());
                    return None;
                }
            }
            assert!(pictures.len() < 1000);
            patience = Duration::from_secs(1);
        }
        Some((pictures, newest, failed))
    };
    let plain = |model: &Path| {
        show(model, None);
        rest().map(|(pictures, ..)| pictures.last().unwrap().clone())
    };
    let Some(plain_c) = plain(&c) else { return };
    let (plain_b, plain_a) = (plain(&b).unwrap(), plain(&a).unwrap());
    assert!(plain_a != plain_b && plain_b != plain_c);

    let time = Some(Duration::from_millis(400));
    show(&b, time);
    let (pictures, newest, _) = rest().unwrap();
    assert!(newest.last() == Some(&b));
    assert!(pictures.len() > 3 && pictures[1..].iter().any(|p| *p != plain_a && *p != plain_b));
    assert!(pictures.last() == Some(&plain_b));

    show(&bad, time);
    let (pictures, newest, failed) = rest().unwrap();
    assert!(newest.iter().all(|model| *model == b));
    assert_eq!(failed, [bad]);
    assert!(pictures.iter().all(|picture| *picture == plain_b));

    show(&a, time);
    while told
        .recv_timeout(Duration::from_secs(60))
        .is_ok_and(|event| matches!(event, Event::Drawn(drawn) if drawn.pixels == plain_b))
    {}
    show(&c, time);
    let (pictures, ..) = rest().unwrap();
    assert!(pictures.len() > 3 && pictures.last() == Some(&plain_c));

    show(&b, Some(Duration::ZERO));
    let (pictures, ..) = rest().unwrap();
    assert!(pictures.iter().all(|p| *p == plain_c || *p == plain_b));
    assert!(pictures.last() == Some(&plain_b));
    fs::remove_dir_all(&folder).unwrap();
}

/// Loads and matches wait for room beside each other and the pictures. However little there is, all is shown.
#[test]
fn many_models_are_all_shown_however_small_the_budget_is() {
    let folder = std::env::temp_dir().join(format!("viewer-budget-{}", std::process::id()));
    fs::create_dir_all(&folder).unwrap();
    let (model, binary) = triangle();
    let bytes = glb(&model, &binary);
    let paths: Vec<_> = (0..7).map(|i| folder.join(format!("{i}.glb"))).collect();
    for path in &paths {
        fs::write(path, &bytes).unwrap();
    }
    // The shadows alone take 32 MB, so beside them there is room for some of the loads, or for none.
    for budget in [96 << 20, 1 << 20] {
        let (tell, told) = mpsc::channel();
        let viewer = Viewer::within(budget, move |event| {
            let _ = tell.send(event);
        });
        let view = |id: usize, model: usize, update| View {
            id: id as u64,
            model: paths[model].clone(),
            width: 64,
            height: 48,
            camera: Camera::default(),
            pitches: Vec::new(),
            update,
        };
        let shown = |mut missing: Vec<(u64, &Path)>| {
            while !missing.is_empty() {
                match told.recv_timeout(Duration::from_secs(60)).unwrap() {
                    Event::Drawn(drawn) => {
                        missing.retain(|&(id, path)| (id, path) != (drawn.id, &*drawn.model));
                    }
                    Event::Failed { model, error } => panic!("{model:?}: {}", error.detail()),
                    Event::Lost(error) => {
                        println!("skipped, no graphics card: {}", error.detail());
                        break;
                    }
                }
            }
        };
        viewer.show((0..6).map(|i| view(i, i, None)).collect());
        shown((0..6).map(|i| (i as u64, &*paths[i])).collect());
        // An update, which needs a load and a match.
        let time = Some(Duration::from_millis(100));
        viewer.show(vec![view(0, 6, time)]);
        shown(vec![(0, &*paths[6])]);
    }
    fs::remove_dir_all(&folder).unwrap();
}

type Triangle = [[f32; 3]; 3];

/// The twelve triangles of a box.
fn block(low: [f32; 3], high: [f32; 3]) -> Vec<Triangle> {
    let mut triangles = Vec::new();
    for axis in 0..3 {
        for (side, far) in [low, high].into_iter().enumerate() {
            let corner = |right: bool, up: bool| {
                let mut place = low;
                place[axis] = far[axis];
                let (x, y) = ((axis + 1) % 3, (axis + 2) % 3);
                place[x] = if right { high[x] } else { low[x] };
                place[y] = if up { high[y] } else { low[y] };
                place
            };
            let [a, b, c, d] = [(false, false), (true, false), (true, true), (false, true)]
                .map(|(right, up)| corner(right, up));
            triangles.extend(if side == 1 {
                [[a, b, c], [a, c, d]]
            } else {
                [[a, c, b], [a, d, c]]
            });
        }
    }
    triangles
}

fn painted(triangles: &[Triangle], color: [u8; 3], format: image::ImageFormat) -> Vec<u8> {
    let mut binary: Vec<u8> = triangles
        .iter()
        .flatten()
        .flatten()
        .flat_map(|value| value.to_le_bytes())
        .collect();
    let places = binary.len();
    let mut picture = Cursor::new(Vec::new());
    image::RgbImage::from_pixel(8, 8, image::Rgb(color))
        .write_to(&mut picture, format)
        .unwrap();
    binary.extend(picture.into_inner());
    let model = json!({
        "asset": { "version": "2.0" },
        "scenes": [{ "nodes": [0] }],
        "nodes": [{ "mesh": 0 }],
        "meshes": [{ "primitives": [{ "attributes": { "POSITION": 0 }, "material": 0 }] }],
        "materials": [{ "pbrMetallicRoughness": {
            "baseColorTexture": { "index": 0 }, "metallicFactor": 0,
        } }],
        "textures": [{ "source": 0 }],
        "images": [{ "bufferView": 1, "mimeType": format.to_mime_type() }],
        "accessors": [{
            "bufferView": 0, "componentType": 5126, "count": triangles.len() * 3, "type": "VEC3",
        }],
        "bufferViews": [
            { "buffer": 0, "byteOffset": 0, "byteLength": places },
            { "buffer": 0, "byteOffset": places, "byteLength": binary.len() - places },
        ],
        "buffers": [{ "byteLength": binary.len() }],
    });
    glb(&model, &binary)
}

#[test]
fn an_update_knows_what_changed_as_it_is_seen() {
    let gpu = match Gpu::new() {
        Ok(gpu) => Arc::new(gpu),
        Err(error) => return println!("skipped, no graphics card: {}", error.detail()),
    };
    const RED: [u8; 3] = [180, 40, 40];
    const GREEN: [u8; 3] = [40, 140, 60];
    const PNG: image::ImageFormat = image::ImageFormat::Png;
    let load = |triangles: &[Triangle], color, format| {
        let limits = Limits {
            cap: 256,
            share: 1 << 28,
        };
        let bytes = painted(triangles, color, format);
        load::load(&gpu, &bytes, limits, &|| false, &|_| {}).unwrap()
    };
    let body = block([-1.0, -1.0, 0.0], [1.0, 1.0, 2.0]);
    let low = block([-1.0, -1.0, 0.0], [1.0, 1.0, 1.2]);
    let mut more = body.clone();
    more.extend(block([-0.2, -0.2, 2.0], [0.2, 0.2, 2.8]));
    // As another export writes it: the triangles in another order, rounded, and the picture as a JPEG.
    let mut again = body.clone();
    again.reverse();
    for triangle in &mut again {
        triangle.rotate_left(1);
        triangle.iter_mut().flatten().for_each(|v| *v += 1e-5);
    }

    let old = load(&body, RED, PNG);
    let change = |triangles: &[Triangle], color, format| {
        let morph = Morph::new(&gpu, &old, &load(triangles, color, format)).unwrap();
        (morph.change.shape, morph.change.surface, morph.ways)
    };
    let kind = |triangles: &[Triangle], color, format| {
        let (shape, surface, _) = change(triangles, color, format);
        (shape, surface)
    };
    assert_eq!(kind(&body, GREEN, PNG), (false, true));
    assert_eq!(kind(&low, RED, PNG), (true, false));
    assert_eq!(kind(&low, GREEN, PNG), (true, true));
    assert_eq!(kind(&again, RED, image::ImageFormat::Jpeg), (false, false));

    let (shape, surface, [olds, news]) = change(&more, RED, PNG);
    assert_eq!((shape, surface), (true, false));
    assert!(olds.iter().all(|way| way.is_still()));
    assert!(news.iter().any(|way| way.alone) && news.iter().any(|way| way.is_still()));
    assert!(news.iter().all(|way| way.alone || way.is_still()));
}
