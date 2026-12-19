//! Best-of-9 timings for each PDF given: opening it, each page's text, and each page's 256-pixel and 1024-pixel
//! thumbnails. `cargo run --release -p pdfworks --example bench -- a.pdf b.pdf`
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
        println!("{path}: {} pages, open {open:.1?}", doc.pages());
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
