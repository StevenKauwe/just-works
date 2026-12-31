//! Writes black and white PDFs that are made up, to try `shrink` and other programs on:
//! `cargo run --release -p pdfworks --example scans -- FOLDER`.
#[path = "../tests/made/mod.rs"]
#[allow(dead_code)]
mod made;
#[path = "../tests/made/scans.rs"]
#[allow(dead_code)]
mod scans;

use made::Pdf;
use scans::Page;

fn main() {
    let folder = std::env::args().nth(1).expect("a folder to write to");
    std::fs::create_dir_all(&folder).unwrap();
    let blank = || Page::new(scans::PAGE.0, scans::PAGE.1, |_, _| false);
    let files: [(&str, Vec<Page>); 6] = [
        ("text", (1..6).map(scans::text).collect()),
        ("scan", (1..6).map(scans::scan).collect()),
        ("drawing", vec![scans::drawing()]),
        ("halftone", vec![scans::halftone()]),
        ("noise", vec![scans::noise(1000, 1000)]),
        ("blank", vec![blank()]),
    ];
    for (name, pages) in files {
        let bytes = scans::pdf(&pages);
        let path = std::path::Path::new(&folder).join(format!("{name}.pdf"));
        println!("{} {} bytes", path.display(), bytes.len());
        std::fs::write(path, bytes).unwrap();
    }
}
