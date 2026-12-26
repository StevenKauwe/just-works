//! Best-of-9 timings for each PDF given: opening it, redacting a box on its first page (which draws every page anew, on
//! every core; RAYON_NUM_THREADS sets how many), the same with a phrase to find (page 1's longest word), shrinking it, each page's text, and each page's 256-pixel and 1024-pixel thumbnails. `cargo run --release -p pdfworks --example bench -- a.pdf b.pdf`
use std::time::{Duration, Instant};

fn best(mut job: impl FnMut()) -> Duration {
    (0..9)
        .map(|_| {
            let start = Instant::now();
            job();
            start.elapsed()
        })
        .min()
        .unwrap()
}

fn main() {
    for path in std::env::args().skip(1) {
        let bytes = std::fs::read(&path).unwrap();
        let open = best(|| drop(pdfworks::open(bytes.clone()).unwrap()));
        let doc = pdfworks::open(bytes).unwrap();
        let what = pdfworks::Redaction {
            boxes: vec![pdfworks::Area {
                page: 0,
                x: 0.0,
                y: 0.0,
                width: 72.0,
                height: 72.0,
            }],
            ..Default::default()
        };
        let redact = best(|| drop(doc.redact(&what).unwrap()));
        let first = doc.text(0).unwrap();
        let phrase = pdfworks::Redaction {
            find: first
                .split_whitespace()
                .max_by_key(|w| w.len())
                .map(str::to_string)
                .into_iter()
                .collect(),
            reviewed: true,
            ..what.clone()
        };
        let find = best(|| drop(doc.redact(&phrase).unwrap()));
        println!(
            "{path}: {} pages, open {open:.1?}, redact {redact:.1?}, with a phrase {find:.1?}, to {} bytes",
            doc.pages(),
            doc.redact(&what).unwrap().pdf.len()
        );
        match doc.shrink(&pdfworks::Shrinking::default()) {
            Ok(new) => {
                let shrink = best(|| drop(doc.shrink(&pdfworks::Shrinking::default()).unwrap()));
                println!(
                    "  shrink {shrink:.1?}, {} to {} bytes",
                    new.report.bytes_in, new.report.bytes_out
                );
            }
            Err(why) => println!("  not shrunk: {why}"),
        }
        for page in 0..doc.pages() {
            let text = best(|| drop(doc.text(page).unwrap()));
            let small = best(|| drop(doc.thumbnail(page, 256, 256).unwrap()));
            let large = best(|| drop(doc.thumbnail(page, 1024, 1024).unwrap()));
            println!(
                "  page {}: text {text:.1?}, 256 px {small:.1?}, 1024 px {large:.1?}",
                page + 1
            );
        }
    }
}
