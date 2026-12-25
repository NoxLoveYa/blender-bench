//! Files that are broken, half-written or made to harm, and that a file is let go.

use std::fs;
use std::io::Cursor;
use std::sync::mpsc;
use std::time::Duration;

use serde_json::{Value, json};

use crate::error::{Error, Problem, Result};
use crate::glb::Glb;
use crate::material::{Surface, surfaces};
use crate::texture::{self, Kind};
use crate::{Camera, Event, View, Viewer, load, scene};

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
            .and_then(|bytes| texture::levels(bytes, Kind::Color, 256));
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
    let view = |id, model: &std::path::Path| View {
        id,
        model: model.into(),
        width: 64,
        height: 48,
        camera: Camera::default(),
        pitches: Vec::new(),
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
