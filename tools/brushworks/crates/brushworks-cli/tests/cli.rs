use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
    time::{SystemTime, UNIX_EPOCH},
};

use brushworks_program::{Program, render, render_with};
use image::imageops;
use serde_json::Value;

fn command(args: &[&Path]) -> Vec<u8> {
    let output = Command::new(env!("CARGO_BIN_EXE_brushworks"))
        .args(args)
        .env("JUST_WORKS_HOME", store())
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    output.stdout
}

/// The just-works store of the commands a test runs: its own, since tests paint the same programs and one of them
/// removes what it saved.
fn store() -> PathBuf {
    let thread = std::thread::current();
    let test = thread.name().expect("called on the test's own thread");
    std::env::temp_dir().join(format!(
        "brushworks-cli-store-{}-{test}",
        std::process::id()
    ))
}

fn directory(test: &str) -> PathBuf {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let path = std::env::temp_dir().join(format!(
        "brushworks-cli-{test}-{}-{now}",
        std::process::id()
    ));
    fs::create_dir(&path).unwrap();
    path
}

#[test]
fn render_expand_reveal_passes_and_sheet() {
    let dir = directory("cli");
    let source = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../brushworks-program/tests/fixtures/example.json");
    let (out, passes, reveal) = (dir.join("out.png"), dir.join("passes"), dir.join("reveal"));
    let output = command(&[
        Path::new("render"),
        &source,
        Path::new("--out"),
        &out,
        Path::new("--passes"),
        &passes,
        Path::new("--reveal"),
        &reveal,
        Path::new("--frames"),
        Path::new("7"),
    ]);
    assert_eq!(std::str::from_utf8(&output).unwrap().lines().count(), 1);
    let stats: Value = serde_json::from_slice(&output).unwrap();
    assert_eq!(stats["device"]["kind"], "cpu");
    assert_eq!(
        stats["device"]["why"],
        "programs keep their paint wet, which the GPU does not lay yet"
    );
    let cpu: Value = serde_json::from_slice(&command(&[
        Path::new("render"),
        &source,
        Path::new("--device"),
        Path::new("cpu"),
    ]))
    .unwrap();
    assert_eq!(cpu["device"]["why"], "asked for");
    for choice in ["gpu", "tpu"] {
        let result = Command::new(env!("CARGO_BIN_EXE_brushworks"))
            .arg("render")
            .arg(&source)
            .args(["--device", choice])
            .env("JUST_WORKS_HOME", store())
            .output()
            .unwrap();
        assert!(!result.status.success());
        if choice == "gpu" {
            assert!(
                String::from_utf8_lossy(&result.stderr).contains("programs keep their paint wet")
            );
        }
    }
    let img = image::open(&out).unwrap();
    assert_eq!(img.color(), image::ColorType::Rgb8);
    let img = img.into_rgb8();
    assert_eq!(img.dimensions(), (144, 96));
    assert_eq!(
        (stats["width"].as_u64(), stats["height"].as_u64()),
        (Some(144), Some(96))
    );
    assert_eq!(stats["target"], brushworks_program::TARGET);
    assert_eq!(stats["rgb_sha256"], jw_store::sha256_hex(img.as_raw()));
    assert!(stats["render_ms"].as_f64().unwrap() >= 0.);

    let program = Program::from_json(&fs::read_to_string(&source).unwrap()).unwrap();
    let mut steps = Vec::new();
    let mut ends = Vec::new();
    let r = render_with(&program, Some(1), &mut |f| {
        if f.after_pass.is_some() {
            ends.push(f.rgb);
        } else {
            steps.push(f.rgb);
        }
    })
    .unwrap();
    assert_eq!(stats["brushstrokes"], r.brushstrokes);
    assert_eq!(stats["pieces"], r.pieces);
    assert_eq!(stats["passes"], r.passes);
    assert_eq!(r.rgb, *img.as_raw());
    assert_eq!(fs::read_dir(&passes).unwrap().count(), 2);
    for (i, name) in ["01-water.png", "02-reeds.png"].iter().enumerate() {
        assert_eq!(
            image::open(passes.join(name))
                .unwrap()
                .into_rgb8()
                .into_raw(),
            ends[i]
        );
    }
    assert_eq!(fs::read_dir(&reveal).unwrap().count(), 7);
    for k in 1..=7 {
        let at = (k * steps.len()).div_ceil(7) - 1;
        assert_eq!(
            image::open(reveal.join(format!("frame-{k:03}.png")))
                .unwrap()
                .into_rgb8()
                .into_raw(),
            steps[at]
        );
    }
    let expanded = command(&[Path::new("expand"), &source]);
    assert!(std::str::from_utf8(&expanded).unwrap().lines().count() > 1);
    assert_eq!(
        render(&Program::from_json(std::str::from_utf8(&expanded).unwrap()).unwrap())
            .unwrap()
            .rgb,
        r.rgb
    );

    let sheet = dir.join("sheet.png");
    command(&[
        Path::new("sheet"),
        &source,
        &sheet,
        Path::new("--height"),
        Path::new("48"),
    ]);
    let sheet = image::open(&sheet).unwrap().into_rgb8();
    assert_eq!(sheet.dimensions(), (152, 48));
    for y in 0..48 {
        for x in 72..80 {
            assert_eq!(sheet.get_pixel(x, y).0, [217, 210, 192]);
        }
    }
    for (i, data) in ends.into_iter().enumerate() {
        let full = image::RgbImage::from_raw(144, 96, data).unwrap();
        let expected = imageops::resize(&full, 72, 48, imageops::FilterType::Triangle);
        assert_eq!(
            imageops::crop_imm(&sheet, 80 * i as u32, 0, 72, 48).to_image(),
            expected
        );
    }
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn empty_painting_and_more_frames_than_strokes() {
    let dir = directory("frames");
    let source = dir.join("program.json");
    let out = dir.join("final.png");
    for (name, items) in [
        ("zero", "[]"),
        (
            "one",
            r##"[{"stroke":{"seed":1,"tool":"flat","color":"#000000","width":3,"path":[[0,5],[14,5]]}}]"##,
        ),
    ] {
        fs::write(
            &source,
            format!(
                r##"{{"format":"brushworks-program/1","canvas":{{"width":16,"height":16,"ground":"#acbdef"}},"passes":[{{"name":"paint","items":{items}}}]}}"##
            ),
        )
        .unwrap();
        let reveal = dir.join(name);
        command(&[
            Path::new("render"),
            &source,
            Path::new("--out"),
            &out,
            Path::new("--reveal"),
            &reveal,
            Path::new("--frames"),
            Path::new("3"),
        ]);
        let expected = fs::read(&out).unwrap();
        for k in 1..=3 {
            assert_eq!(
                fs::read(reveal.join(format!("frame-{k:03}.png"))).unwrap(),
                expected
            );
        }
    }
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn lint_advises_and_exits_zero() {
    let source = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../brushworks-program/tests/fixtures/example.json");
    let text = String::from_utf8(command(&[Path::new("lint"), &source])).unwrap();
    assert!(text.starts_with("thickness: lights/darks "), "{text}");
    let json: Value = serde_json::from_slice(&command(&[
        Path::new("lint"),
        &source,
        Path::new("--focus"),
        Path::new("0,0,72,96"),
        Path::new("--json"),
    ]))
    .unwrap();
    assert!(json["findings"].is_array());
    assert!(json["thickness"]["focus_over_rest"].as_f64().unwrap() > 0.);
}

#[test]
fn figure_reports_and_draws_a_cropped_sheet() {
    let dir = directory("figure");
    let source = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../brushworks-program/tests/fixtures/figure.json");
    let args = [Path::new("figure"), &source];
    let json: Value =
        serde_json::from_slice(&command(&[args[0], args[1], Path::new("--json")])).unwrap();
    let faces = json[0]["faces"].as_array().unwrap();
    assert!(
        faces
            .iter()
            .any(|f| f["region"] == "maid.head.cheek-l" && f["planned_l"].is_number())
    );
    assert!(faces.iter().all(|f| f.get("painted_l").is_none()));
    let text = String::from_utf8(command(&args)).unwrap();
    assert!(text.contains("yaw -25.00") && text.contains("planned L*"));

    let under = dir.join("under.png");
    image::RgbImage::from_pixel(144, 128, image::Rgb([16, 32, 48]))
        .save(&under)
        .unwrap();
    let painted = dir.join("painted.png");
    image::RgbImage::from_pixel(144, 128, image::Rgb([128, 128, 128]))
        .save(&painted)
        .unwrap();
    let sheet = dir.join("sheet.png");
    let output = command(&[
        args[0],
        args[1],
        Path::new("--json"),
        Path::new("--sheet"),
        &sheet,
        Path::new("--crop"),
        Path::new("0,0,115,120"),
        Path::new("--zoom"),
        Path::new("3"),
        Path::new("--under"),
        &under,
        Path::new("--painted"),
        &painted,
    ]);
    let measured: Value = serde_json::from_slice(&output).unwrap();
    for f in measured[0]["faces"].as_array().unwrap() {
        if f["visible"].as_bool().unwrap() {
            assert!((f["painted_l"].as_f64().unwrap() - 53.585).abs() < 0.01);
        } else {
            assert!(f["painted_l"].is_null());
        }
    }
    let image = image::open(&sheet).unwrap().into_rgb8();
    assert_eq!(image.dimensions(), (345, 360));
    assert_eq!(image.get_pixel(0, 0).0, [16, 32, 48]);
    assert!(image.pixels().any(|p| p.0 == [255, 0, 255]));
    assert!(image.pixels().any(|p| p.0 == [128; 3]));

    command(&[args[0], args[1], Path::new("--sheet"), &sheet]);
    let image = image::open(&sheet).unwrap().into_rgb8();
    assert_eq!(image.dimensions(), (288, 256));
    assert_eq!(image.get_pixel(0, 0).0, [217, 210, 192]);
    let failure = Command::new(env!("CARGO_BIN_EXE_brushworks"))
        .args(args)
        .arg("--painted")
        .arg(&sheet)
        .output()
        .unwrap();
    assert!(
        !failure.status.success()
            && String::from_utf8_lossy(&failure.stderr).contains("canvas size 144x128")
    );
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn figure_reports_how_far_a_painting_draws_each_landmark_from_the_construction() {
    let dir = directory("figure-drawn");
    let source = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../brushworks-program/tests/fixtures/figure.json");
    let json: Value = serde_json::from_slice(&command(&[
        Path::new("figure"),
        &source,
        Path::new("--json"),
    ]))
    .unwrap();
    let at = |name: &str| {
        json[0]["landmarks"]
            .as_array()
            .unwrap()
            .iter()
            .find(|l| l["name"] == name)
            .unwrap()["at"]
            .clone()
    };
    let (nose, chin) = (at("nose"), at("chin"));
    // The nose drawn where the construction puts it; the chin drawn 3 px right and 4 px low.
    let drawn = dir.join("drawn.json");
    let points = serde_json::json!({"maid": {"nose": nose, "chin": [chin[0].as_f64().unwrap() + 3., chin[1].as_f64().unwrap() + 4.]}});
    fs::write(&drawn, points.to_string()).unwrap();
    let sheet = dir.join("sheet.png");
    let output = command(&[
        Path::new("figure"),
        &source,
        Path::new("--json"),
        Path::new("--drawn"),
        &drawn,
        Path::new("--sheet"),
        &sheet,
    ]);
    let report: Value = serde_json::from_slice(&output).unwrap();
    let drawing = &report[0]["drawing"];
    let point = |name: &str| {
        drawing["landmarks"]
            .as_array()
            .unwrap()
            .iter()
            .find(|l| l["name"] == name)
            .unwrap()
            .clone()
    };
    assert!(point("nose")["distance"].as_f64().unwrap() < 1e-9);
    assert!((point("chin")["distance"].as_f64().unwrap() - 5.).abs() < 1e-9);
    assert!((drawing["rms"].as_f64().unwrap() - (12.5f64).sqrt()).abs() < 1e-9);
    assert!(
        image::open(&sheet)
            .unwrap()
            .into_rgb8()
            .pixels()
            .any(|p| p.0 == [255, 140, 0])
    );
    let text = String::from_utf8(command(&[
        Path::new("figure"),
        &source,
        Path::new("--drawn"),
        &drawn,
    ]))
    .unwrap();
    assert!(text.contains("drawing rms 3.5 px"));
    fs::write(&drawn, r#"{"maid": {"no-such": [1, 2]}}"#).unwrap();
    let failure = Command::new(env!("CARGO_BIN_EXE_brushworks"))
        .arg("figure")
        .arg(&source)
        .arg("--drawn")
        .arg(&drawn)
        .output()
        .unwrap();
    assert!(
        !failure.status.success()
            && String::from_utf8_lossy(&failure.stderr).contains("unknown landmark")
    );
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn figure_measures_feathered_pixel_coverage() {
    let dir = directory("figure-coverage");
    let source = dir.join("program.json");
    let program = serde_json::json!({
        "format":"brushworks-program/1","canvas":{"width":16,"height":16,"ground":"#000000"},"passes":[],
        "figures":{"study":{"canon":{"name":"box","joints":[{"name":"root"}],"landmarks":{},"solids":[
            {"name":"block","joint":"root","box":{"centre":[0,0,0],"size":[8,8,2]}}
        ]},"place":{"at":[8,8],"scale":1},"feather":1}}
    });
    fs::write(&source, program.to_string()).unwrap();
    let painted = dir.join("edge.png");
    image::RgbImage::from_fn(16, 16, |x, _| {
        image::Rgb(if x == 3 { [255; 3] } else { [0; 3] })
    })
    .save(&painted)
    .unwrap();
    let output = command(&[
        Path::new("figure"),
        &source,
        Path::new("--json"),
        Path::new("--painted"),
        &painted,
    ]);
    let report: Value = serde_json::from_slice(&output).unwrap();
    let front = report[0]["faces"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["face"] == "front")
        .unwrap();
    // The white column is just outside the square. Only the feather admits any of its light.
    let (mut total, mut white) = (0., 0.);
    for y in 0..16 {
        for x in 0..16 {
            let (px, py) = (f64::from(x) + 0.5, f64::from(y) + 0.5);
            let dx = (4. - px).max(px - 12.);
            let dy = (4. - py).max(py - 12.);
            let d = if dx.max(dy) < 0. {
                -dx.max(dy)
            } else {
                -dx.max(0.).hypot(dy.max(0.))
            };
            let t = (0.5 + 0.5 * d).clamp(0., 1.);
            let w = t * t * (3. - 2. * t);
            total += w;
            if x == 3 {
                white += w;
            }
        }
    }
    assert!((front["painted_l"].as_f64().unwrap() - 100. * white / total).abs() < 1e-5);
    assert!(front["planned_l"].is_null());
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn render_and_expand_at_match_the_animation_frames() {
    let dir = directory("animation");
    let source = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../brushworks-program/tests/fixtures/animation.json");
    let out = dir.join("at.png");
    let reveal = dir.join("reveal");
    let passes = dir.join("passes");
    let arg = Path::new::<str>;
    let stats: Value = serde_json::from_slice(&command(&[
        arg("render"),
        &source,
        arg("--out"),
        &out,
        arg("--at"),
        arg("2"),
        arg("--passes"),
        &passes,
        arg("--reveal"),
        &reveal,
        arg("--frames"),
        arg("2"),
    ]))
    .unwrap();
    assert_eq!(
        fs::read(&out).unwrap(),
        fs::read(reveal.join("frame-002.png")).unwrap()
    );
    assert_eq!(
        fs::read(&out).unwrap(),
        fs::read(passes.join("05-background.png")).unwrap()
    );
    let explicit = command(&[arg("expand"), &source, arg("--at"), arg("2")]);
    let expanded: Value = serde_json::from_slice(&explicit).unwrap();
    assert!(expanded.get("timeline").is_none() && expanded.get("figures").is_none());
    let replay = dir.join("expanded.json");
    fs::write(&replay, explicit).unwrap();
    let painted: Value =
        serde_json::from_slice(&command(&[arg("render"), &replay, arg("--out"), &out])).unwrap();
    assert_eq!(painted["rgb_sha256"], stats["rgb_sha256"]);

    let frames = dir.join("frames");
    let lines = String::from_utf8(command(&[
        arg("animate"),
        &source,
        &frames,
        arg("--first"),
        arg("0"),
        arg("--last"),
        arg("1"),
    ]))
    .unwrap();
    let program = Program::from_json(&fs::read_to_string(&source).unwrap()).unwrap();
    assert_eq!(fs::read_dir(&frames).unwrap().count(), 2);
    assert_eq!(lines.lines().count(), 2);
    for (k, line) in lines.lines().enumerate() {
        let frame: Value = serde_json::from_str(line).unwrap();
        let t = program.frame_time(k);
        assert_eq!(frame["frame"], k);
        assert_eq!(frame["device"]["kind"], "cpu");
        let time = frame["t"].to_string();
        let single: Value = serde_json::from_slice(&command(&[
            arg("render"),
            &source,
            arg("--at"),
            Path::new(&time),
        ]))
        .unwrap();
        assert_eq!(frame["rgb_sha256"], single["rgb_sha256"]);
        assert_eq!(frame["t"], t);
        let rgb = image::open(frames.join(format!("f{k:05}.png")))
            .unwrap()
            .into_rgb8()
            .into_raw();
        assert_eq!(frame["rgb_sha256"], jw_store::sha256_hex(&rgb));
        assert_eq!(rgb, brushworks_program::render_at(&program, t).unwrap().rgb);
        assert_ne!(frame["rgb_sha256"], stats["rgb_sha256"]);
    }
    for args in [
        vec![arg("animate"), &replay, &frames],
        vec![arg("animate"), &source, &frames, arg("--last"), arg("48")],
        vec![arg("expand"), &source, arg("--at"), arg("NaN")],
        vec![
            arg("render"),
            &source,
            arg("--out"),
            &out,
            arg("--at"),
            arg("inf"),
        ],
        vec![arg("render"), &source, arg("--reveal"), &frames],
    ] {
        assert!(
            !Command::new(env!("CARGO_BIN_EXE_brushworks"))
                .args(args)
                .output()
                .unwrap()
                .status
                .success()
        );
    }
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn render_saves_to_the_store_once_with_its_passes() {
    let dir = directory("store");
    let source = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../brushworks-program/tests/fixtures/example.json");
    let arg = Path::new::<str>;
    let first: Value = serde_json::from_slice(&command(&[
        arg("render"),
        &source,
        arg("--passes"),
        &dir.join("p1"),
    ]))
    .unwrap();
    let id = first["id"].as_str().unwrap();
    assert!(
        id.starts_with("brushworks.render:") && first["reused"] == false,
        "{first}"
    );
    assert!(first["rgb_sha256"].is_string());
    // the same painting again: found, not painted; its passes still come out
    let again: Value = serde_json::from_slice(&command(&[
        arg("render"),
        &source,
        arg("--passes"),
        &dir.join("p2"),
        arg("--out"),
        &dir.join("again.png"),
    ]))
    .unwrap();
    assert_eq!(
        (again["id"].as_str(), again["reused"].as_bool()),
        (Some(id), Some(true))
    );
    assert_eq!(
        fs::read_dir(dir.join("p1")).unwrap().count(),
        fs::read_dir(dir.join("p2")).unwrap().count()
    );
    let png = image::open(dir.join("again.png")).unwrap().into_rgb8();
    assert_eq!(first["rgb_sha256"], jw_store::sha256_hex(png.as_raw()));
    // the stored program renders by id too, and the render shows what it was made from
    let shown: Value =
        serde_json::from_slice(&command(&[arg("show"), arg(id), arg("--json")])).unwrap();
    assert_eq!(shown["inputs"][0]["role"], "program");
    assert_eq!(shown["params"]["passes"], true);
    assert!(
        shown["files"]
            .as_array()
            .unwrap()
            .iter()
            .any(|f| f == "render.png")
    );
    command(&[arg("rm"), arg(id)]);
    fs::remove_dir_all(dir).unwrap();
}
