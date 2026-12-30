//! Files as programs write them, and files made to do harm.
mod made;

use made::*;
use meshworks::{Error, Kind, MAX_TRIANGLES, Mesh, Options, Report, Verdict};
use std::io::Write;
use zip::write::SimpleFileOptions;

const CORE: &str = r#"xmlns="http://schemas.microsoft.com/3dmanufacturing/core/2015/02""#;
const RELS: &str = r#"<?xml version="1.0"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Target="/3D/part.model" Id="a" Type="http://schemas.microsoft.com/3dmanufacturing/2013/01/3dmodel"/></Relationships>"#;

fn check(bytes: &[u8]) -> Result<Report, Error> {
    Mesh::read(bytes)?.check(&Options::default())
}

#[track_caller]
fn refused(bytes: &[u8], says: &str) {
    let error = Mesh::read(bytes)
        .expect_err("this should be refused")
        .to_string();
    assert!(error.contains(says), "{error:?} does not say {says:?}");
}

fn zipped(files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for (name, bytes) in files {
        zip.start_file(*name, SimpleFileOptions::default()).unwrap();
        zip.write_all(bytes).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

/// A package with one model file.
fn package(model: &str) -> Vec<u8> {
    zipped(&[
        ("_rels/.rels", RELS.as_bytes()),
        ("3D/part.model", model.as_bytes()),
    ])
}

/// A mesh as 3MF writes it.
fn mesh(part: &Part) -> String {
    let vertices: String = part
        .iter()
        .map(|[x, y, z]| format!("<vertex x=\"{x}\" y=\"{y}\" z=\"{z}\"/>"))
        .collect();
    let triangles: String = (0..part.len() / 3)
        .map(|t| {
            format!(
                "<triangle v1=\"{}\" v2=\"{}\" v3=\"{}\"/>",
                t * 3,
                t * 3 + 1,
                t * 3 + 2
            )
        })
        .collect();
    format!("<mesh><vertices>{vertices}</vertices><triangles>{triangles}</triangles></mesh>")
}

fn object(id: u32, inside: &str) -> String {
    format!("<object id=\"{id}\" type=\"model\">{inside}</object>")
}

fn model(attributes: &str, objects: &str, items: &str) -> String {
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!-- made up > \"quoted\" --><model {CORE} {attributes}><metadata name=\"Title\">a &lt;b&gt; c</metadata><resources>{objects}</resources><build>{items}</build></model>"
    )
}

fn text_stl(part: &Part, name: &str) -> String {
    let mut out = format!("solid {name}\r\n");
    for t in part.as_chunks::<3>().0 {
        out += "  facet normal 0 0 0\r\n    outer loop\r\n";
        for [x, y, z] in t {
            out += &format!("      vertex {x:e} {y:.6} {z}\r\n");
        }
        out += "    endloop\r\n  endfacet\r\n";
    }
    out + &format!("endsolid {name}\r\n")
}

#[test]
fn stl_binary_and_text_are_the_same() {
    let part = block([0.0; 3], [10.0, 20.0, 5.0]);
    let mut solid = stl(&part);
    solid[..17].copy_from_slice(b"solid exported by");
    let mut longer = stl(&part);
    longer.extend(b"trailing words");
    let text = text_stl(&part, "box");
    let two = text.clone() + &text_stl(&moved(part.clone(), [50.0, 0.0, 0.0]), "another");
    for (bytes, triangles) in [
        (stl(&part), 12),
        (solid, 12),
        (longer, 12),
        (text.clone().into_bytes(), 12),
        (text.to_uppercase().into_bytes(), 12),
        (two.into_bytes(), 24),
    ] {
        let r = check(&bytes).unwrap();
        assert_eq!(r.mesh.triangles, triangles);
        assert!(r.mesh.watertight && r.findings.is_empty());
        assert_eq!(r.mesh.bounds.min, [0.0; 3]);
        assert_eq!(r.mesh.size[2], 5.0);
    }
}

#[test]
fn stl_that_lies_is_refused() {
    let part = block([0.0; 3], [10.0; 3]);
    let mut lies = stl(&part);
    lies[80..84].copy_from_slice(&u32::MAX.to_le_bytes());
    refused(
        &lies,
        "says it holds 4294967295 triangles, and there is room for 12",
    );
    refused(&stl(&part)[..400], "room for 6");
    refused(&stl(&Vec::new()), "no triangles");
    refused(b"", "not an STL or a 3MF");
    refused(b"hello", "not an STL or a 3MF");
    refused(b"solid nothing\nendsolid nothing\n", "no triangles");
    let text = text_stl(&part, "box");
    refused(
        text.replacen("vertex", "vertex x", 1).as_bytes(),
        "line 4: a vertex needs three numbers",
    );
    refused(&text.as_bytes()[..text.len() / 2], "damaged");
    refused(
        text.replacen("endfacet", "vertex 1 2 3\nendfacet", 1)
            .as_bytes(),
        "a facet needs three corners",
    );
    for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        let mut part = part.clone();
        part[4][1] = bad;
        assert_eq!(Mesh::read(&stl(&part)).unwrap_err(), Error::NotANumber(2));
        refused(text_stl(&part, "box").as_bytes(), "not a number");
    }
    for far in [1e7, 3e38] {
        refused(
            &stl(&moved(part.clone(), [far, 0.0, 0.0])),
            "are its units right?",
        );
        refused(
            &stl(&[part.clone(), moved(part.clone(), [far, 0.0, 0.0])].concat()),
            "are its units right?",
        );
    }
    // As big as is allowed, with far too many layers for its height or not.
    let tall = Mesh::read(&stl(&block([0.0; 3], [10.0, 10.0, 9_999.0]))).unwrap();
    let options = Options {
        layer_height: 0.05,
        ..Options::default()
    };
    assert_eq!(tall.check(&options).unwrap_err(), Error::TooManyLayers);
}

#[test]
fn threemf_places_copies_in_its_own_units() {
    // A cube of one inch; a tower of it and a copy on top; two towers, one of them mirrored.
    let cube = object(1, &mesh(&block([0.0; 3], [1.0; 3])));
    let tower = object(
        2,
        "<components><component objectid=\"1\"/><component objectid=\"1\" transform=\"1 0 0 0 1 0 0 0 1 0 0 1\"/></components>",
    );
    let items = "<item objectid=\"2\" transform=\"1 0 0 0 1 0 0 0 1 3 0 0\"/><item objectid=\"2\" transform=\"-1 0 0 0 1 0 0 0 1 0 0 0\"/><item objectid=\"1\" transform=\"1 0 0 0 1 0 0 0 1 9 9 9\" printable=\"0\"/>";
    let r = check(&package(&model("unit=\"inch\"", &(cube + &tower), items))).unwrap();
    assert_eq!(r.mesh.triangles, 48);
    for (got, want) in r.mesh.size.iter().zip([5.0 * 25.4, 25.4, 2.0 * 25.4]) {
        assert!((got - want).abs() < 1e-9, "{got} {want}");
    }
    assert!(
        (r.mesh.volume - 4.0 * 25.4f64.powi(3)).abs() < 1e-6,
        "{}",
        r.mesh.volume
    );
    assert_eq!((r.mesh.shells, r.mesh.inside_out_shells), (4, Some(0)));
    assert!(
        r.findings.iter().all(|f| f.kind == Kind::NonManifold),
        "{:?}",
        r.findings
    );
    // Turned: a quarter turn around x lays y along z. The order of a component's turn and its item's matters.
    let bar = object(1, &mesh(&block([0.0; 3], [1.0, 2.0, 3.0])));
    let shifted = object(
        2,
        "<components><component objectid=\"1\" transform=\"1 0 0 0 1 0 0 0 1 0 0 10\"/></components>",
    );
    let item = "<item objectid=\"2\" transform=\"1 0 0 0 0 1 0 -1 0 0 0 100\"/>";
    let r = check(&package(&model("", &(bar + &shifted), item))).unwrap();
    assert_eq!(r.mesh.bounds.min, [0.0, -13.0, 100.0]);
    assert_eq!(r.mesh.bounds.max, [1.0, -10.0, 102.0]);
}

#[test]
fn threemf_reads_what_slicers_write() {
    let part = mesh(&block([0.0; 3], [10.0; 3]));
    // Objects in a file of their own, as the production extension has it.
    let inner = model("", &object(7, &part), "");
    let production = r#"xmlns:p="http://schemas.microsoft.com/3dmanufacturing/production/2015/06" requiredextensions="p""#;
    let outer = model(
        production,
        &object(
            1,
            "<components><component p:path=\"/3D/Objects/a&amp;b.model\" objectid=\"7\"/></components>",
        ),
        "<item objectid=\"1\"/>",
    );
    let file = zipped(&[
        ("_rels/.rels", RELS.as_bytes()),
        ("3D/part.model", outer.as_bytes()),
        ("3D/Objects/a&b.model", inner.as_bytes()),
        ("Metadata/thumbnail.png", b"not read"),
    ]);
    assert_eq!(check(&file).unwrap().mesh.triangles, 12);
    // Without relationships, the usual name; and names with a prefix for the core.
    let prefixed = model("", &object(1, &part), "<item objectid=\"1\"/>")
        .replace("xmlns=", "xmlns:c=")
        .replace("</", "</c:")
        .replace('<', "<c:")
        .replace("<c:/c:", "</c:")
        .replace("<c:?", "<?")
        .replace("<c:!", "<!");
    let file = zipped(&[("3D/3dmodel.model", prefixed.as_bytes())]);
    assert_eq!(check(&file).unwrap().mesh.triangles, 12);
    // Another extension's vertices and triangles are not the part's.
    let extra = part.clone()
        + "<s:vertices><s:vertex x=\"900\" y=\"0\" z=\"0\"/></s:vertices><s:triangle v1=\"99\"/>";
    let file = package(&model(
        "xmlns:s=\"made-up\"",
        &object(1, &extra),
        "<item objectid=\"1\"/>",
    ));
    assert_eq!(check(&file).unwrap().mesh.triangles, 12);
    let file = package(&model(
        "xmlns:s=\"made-up\" requiredextensions=\"s\"",
        &object(1, &extra),
        "<item objectid=\"1\"/>",
    ));
    assert_eq!(
        Mesh::read(&file).unwrap_err(),
        Error::Needs("made-up".into())
    );
}

#[test]
fn threemf_that_breaks_the_rules_is_refused() {
    let part = mesh(&block([0.0; 3], [10.0; 3]));
    let item = "<item objectid=\"1\"/>";
    let of = |objects: &str| package(&model("", objects, item));
    refused(b"PK\x03\x04 and nothing", "damaged");
    refused(&zipped(&[("a.txt", b"hello")]), "not an STL or a 3MF");
    refused(&of(""), "there is no object 1");
    refused(&of(&object(1, "")), "no triangles");
    refused(
        &of(&object(1, &part.replacen("v1=\"0\"", "v1=\"36\"", 1))),
        "a corner it does not have",
    );
    refused(
        &of(&object(1, &part.replacen("v1=\"0\"", "v1=\"-1\"", 1))),
        "three corners",
    );
    refused(
        &of(&object(1, &part.replacen("x=\"0\"", "x=\"wide\"", 1))),
        "three numbers",
    );
    refused(
        &of(&object(1, &part.replacen("x=\"0\"", "x=\"NaN\"", 1))),
        "not a number",
    );
    refused(
        &of(&object(1, &part.replacen("x=\"0\"", "x=\"1e999\"", 1))),
        "not a number",
    );
    refused(
        &package(&model("unit=\"league\"", &object(1, &part), item)),
        "no such unit",
    );
    refused(
        &package(&model(
            "",
            &object(1, &part),
            "<item objectid=\"1\" transform=\"1 0 0\"/>",
        )),
        "twelve numbers",
    );
    let whole = model("", &object(1, &part), item);
    refused(&package(&whole[..whole.len() / 2]), "");
    refused(
        &package(&whole.replacen("<model", "<!DOCTYPE x [<!ENTITY a \"b\">]><model", 1)),
        "document type",
    );
    // Objects made of themselves, at once and in a round.
    let made_of = |id: u32| format!("<components><component objectid=\"{id}\"/></components>");
    refused(&of(&object(1, &made_of(1))), "made of itself");
    refused(
        &of(&(object(1, &made_of(2)) + &object(2, &made_of(3)) + &object(3, &made_of(1)))),
        "made of itself",
    );
    let deep: String = (1..200).map(|i| object(i, &made_of(i + 1))).collect();
    refused(&of(&(deep + &object(200, &part))), "too deep");
}

/// A few hundred bytes that ask for 12 × 10^40 triangles, or for as many copies of nothing.
#[test]
fn copies_of_copies_are_counted_before_they_are_made() {
    let ten = |id: u32| {
        format!(
            "<components>{}</components>",
            format!("<component objectid=\"{id}\"/>").repeat(10)
        )
    };
    let layers: String = (1..41).map(|i| object(i, &ten(i + 1))).collect();
    let item = "<item objectid=\"1\"/>";
    let part = object(41, &mesh(&block([0.0; 3], [10.0; 3])));
    let file = package(&model("", &(layers.clone() + &part), item));
    assert_eq!(
        Mesh::read(&file).unwrap_err(),
        Error::TooManyTriangles(u64::MAX)
    );
    let file = package(&model("", &(layers + &object(41, "")), item));
    assert_eq!(Mesh::read(&file).unwrap_err(), Error::Empty);
}

/// Small files that unpack to far more, in each place a reader might gather it.
#[test]
fn threemf_made_to_take_forever_is_refused_or_quick() {
    let part = mesh(&block([0.0; 3], [10.0; 3]));
    // Each object made of the one before, looked into every fifty so that no look goes deep.
    let chain: String = (2..=20_000)
        .map(|i| {
            object(
                i,
                &format!(
                    "<components><component objectid=\"{}\"/></components>",
                    i - 1
                ),
            )
        })
        .collect();
    let items: String = (1..=400)
        .map(|i| format!("<item objectid=\"{}\"/>", i * 50))
        .collect();
    refused(
        &package(&model("", &(object(1, &part) + &chain), &items)),
        "too deep",
    );
    // Copies of nothing in every one of many copies.
    let nothing = "<component objectid=\"2\"/>".repeat(100_000);
    let objects = object(2, "") + &object(1, &format!("{part}<components>{nothing}</components>"));
    let r = check(&package(&model(
        "",
        &objects,
        &"<item objectid=\"1\"/>".repeat(300),
    )))
    .unwrap();
    assert_eq!(r.mesh.triangles, 12 * 300);
    // Other files by the thousand, and one with a very long name.
    let paths = |n: usize, long: usize| -> String {
        (0..n)
            .map(|i| format!("<item objectid=\"1\" p:path=\"/{i:0long$}\"/>"))
            .collect()
    };
    for items in [paths(20_000, 1), paths(1, 5_000)] {
        refused(
            &package(&model("", &object(1, &part), &items)),
            "too many files",
        );
    }
    // Extensions by the thousand, all of them known.
    let names: String = (0..20_000).map(|i| format!("q{i}=\"\" ")).collect();
    let needs = format!(
        "{names} xmlns:m=\"http://schemas.microsoft.com/3dmanufacturing/material/2015/02\" requiredextensions=\"{}\"",
        "m ".repeat(100_000)
    );
    let r = check(&package(&model(
        &needs,
        &object(1, &part),
        "<item objectid=\"1\"/>",
    )))
    .unwrap();
    assert_eq!(r.mesh.triangles, 12);
}

#[test]
fn a_grid_of_bars_is_checked_or_refused() {
    let bars = |n: usize| -> Part {
        (0..n)
            .flat_map(|i| {
                let at = i as f64;
                [
                    block([at, -1.0, 0.0], [at + 0.5, n as f64, 1.0]),
                    block([-1.0, at, 0.0], [n as f64, at + 0.5, 1.0]),
                ]
            })
            .flatten()
            .collect()
    };
    assert!(check(&stl(&bars(100))).unwrap().findings.is_empty());
    assert_eq!(check(&stl(&bars(1_000))).unwrap_err(), Error::TooTangled);
}

#[test]
fn a_zip_bomb_is_passed_over_or_refused() {
    let big = 64 << 20;
    let whole = model(
        "",
        &object(1, &mesh(&block([0.0; 3], [10.0; 3]))),
        "<item objectid=\"1\"/>",
    );
    // Spaces between tags, a comment and a text: 64 MB each, read through in a small buffer.
    for (from, to) in [
        (" ", " "),
        ("<!--", "-->"),
        ("<metadata name=\"a\">", "</metadata>"),
    ] {
        let long = whole.replacen(
            "<resources>",
            &format!("{from}{}{to}<resources>", " ".repeat(big)),
            1,
        );
        let file = package(&long);
        assert!(file.len() < 1 << 20);
        assert_eq!(check(&file).unwrap().mesh.triangles, 12);
    }
    // One tag that never ends.
    let long = whole.replacen(
        "<resources>",
        &format!("<resources a=\"{}\">", " ".repeat(big)),
        1,
    );
    refused(&package(&long), "a tag without an end");
    // More triangles than allowed, 1,000 to one.
    let line = "<triangle v1=\"0\" v2=\"1\" v3=\"2\"/>".repeat(MAX_TRIANGLES + 1);
    let file = package(&whole.replacen("</triangles>", &format!("{line}</triangles>"), 1));
    assert!(file.len() < 4 << 20);
    refused(&file, "more than the 10000000");
}

/// Whatever is done to a file, it is read or refused, and never brings the reader down.
#[test]
fn damaged_files_do_not_panic() {
    let part = [block([0.0; 3], [2.0; 3]), ball(1.5, 6, 8)].concat();
    let files = [
        stl(&part),
        text_stl(&part, "box").into_bytes(),
        package(&model(
            "",
            &object(1, &mesh(&part)),
            "<item objectid=\"1\"/>",
        )),
    ];
    let mut seed = 0x9e37_79b9_7f4a_7c15u64;
    let mut random = |n: usize| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed % n as u64) as usize
    };
    let mut read = 0;
    for file in &files {
        for _ in 0..1500 {
            let mut bytes = file.clone();
            for _ in 0..1 + random(4) {
                let at = random(bytes.len());
                match random(3) {
                    0 => bytes[at] = random(256) as u8,
                    1 => bytes.truncate(at.max(1)),
                    _ => bytes[at] ^= 1 << random(8),
                }
            }
            if let Ok(mesh) = Mesh::read(&bytes) {
                // Coarse layers: a corner may have gone 10 m away.
                let options = Options {
                    layer_height: 5.0,
                    ..Options::default()
                };
                read += usize::from(mesh.check(&options).is_ok());
            }
        }
    }
    assert!(read > 500, "only {read} were read");
}

/// Thousands of plates through each other: far more crossings than any part has, and still an answer.
#[test]
fn a_tangle_is_checked() {
    let plate = block([-50.0, -0.3, 0.0], [50.0, 0.3, 2.0]);
    let tangle: Part = (0..400)
        .flat_map(|i| spun(plate.clone(), f64::from(i) * 0.45))
        .collect();
    let r = check(&stl(&tangle)).unwrap();
    assert_eq!(r.mesh.shells, 400);
    // Loose triangles by the thousand, none of them touching.
    let loose: Part = (0..20_000)
        .flat_map(|i| {
            let (x, y) = (f64::from(i % 200), f64::from(i / 200));
            [[x, y, 0.0], [x + 0.7, y, 0.3], [x, y + 0.7, 1.0]]
        })
        .collect();
    let r = check(&stl(&loose)).unwrap();
    assert_eq!((r.mesh.shells, r.mesh.nested_shells), (20_000, None));
    assert_eq!(r.findings.len(), meshworks::MAX_FINDINGS);
    assert!(r.omitted > 0);
}

/// Two posts under a beam, and a block that fills the gap: plastic if it is a part, nothing if it only sets how the
/// gap's surroundings are filled.
#[test]
fn parts_that_only_carry_settings_are_not_plastic() {
    let posts = [
        block([0.0; 3], [2.0, 10.0, 10.0]),
        block([32.0, 0.0, 0.0], [34.0, 10.0, 10.0]),
        block([0.0, 0.0, 10.0], [34.0, 10.0, 12.0]),
    ]
    .concat();
    let filler = block([1.0, 0.0, 0.0], [33.0, 10.0, 11.0]);
    let verdict = |file: &[u8]| check(file).map(|r| (r.verdict, r.mesh.triangles));

    // An object made of others, each named in the settings.
    let whole = |config: &str| {
        let objects = object(1, &mesh(&posts))
            + &object(2, &mesh(&filler))
            + &object(
                3,
                "<components><component objectid=\"1\"/><component objectid=\"2\"/></components>",
            );
        let model = model("", &objects, "<item objectid=\"3\"/>");
        zipped(&[
            ("3D/3dmodel.model", model.as_bytes()),
            ("Metadata/model_settings.config", config.as_bytes()),
        ])
    };
    let config = |object: u32, kind: &str| {
        format!(
            "<config><object id=\"{object}\"><part id=\"1\" subtype=\"normal_part\"/><part id=\"2\" subtype=\"{kind}\"><metadata key=\"name\" value=\"a\"/></part></object></config>"
        )
    };
    assert_eq!(
        verdict(&whole(&config(3, "normal_part"))),
        Ok((Verdict::Good, 48))
    );
    for kind in ["modifier_part", "support_blocker", "support_enforcer"] {
        assert_eq!(
            verdict(&whole(&config(3, kind))),
            Ok((Verdict::Errors, 36)),
            "{kind}"
        );
    }
    // Said of another object, it is not about this one.
    assert_eq!(
        verdict(&whole(&config(4, "modifier_part"))),
        Ok((Verdict::Good, 48))
    );
    refused(&whole(&config(3, "negative_part")), "negative parts");

    // One mesh, with the settings telling its parts by their triangles.
    let whole = |kind: &str| {
        let all = [filler.clone(), posts.clone()].concat();
        let model = model("", &object(1, &mesh(&all)), "<item objectid=\"1\"/>");
        let config = format!(
            "<config><object id=\"1\"><metadata type=\"object\" key=\"name\" value=\"a\"/><volume firstid=\"0\" lastid=\"11\"><metadata type=\"volume\" key=\"volume_type\" value=\"{kind}\"/></volume><volume firstid=\"12\" lastid=\"47\"><metadata type=\"volume\" key=\"volume_type\" value=\"ModelPart\"/></volume></object></config>"
        );
        zipped(&[
            ("3D/3dmodel.model", model.as_bytes()),
            ("Metadata/Slic3r_PE_model.config", config.as_bytes()),
        ])
    };
    assert_eq!(verdict(&whole("ModelPart")), Ok((Verdict::Good, 48)));
    for kind in ["ParameterModifier", "SupportBlocker", "SupportEnforcer"] {
        assert_eq!(verdict(&whole(kind)), Ok((Verdict::Errors, 36)), "{kind}");
    }
    refused(&whole("NegativeVolume"), "negative parts");
}
