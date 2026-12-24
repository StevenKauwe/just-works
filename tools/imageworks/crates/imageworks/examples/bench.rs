//! Time `fit` on pictures: `cargo run --release -p imageworks --example bench -- [--runs N] [--format F]
//! [--quality Q | --target T] [--box N] [--batch N] FILE...`. Prints the median and best wall time of N runs per file, after one warm-up run.
//! With `--batch N`, each run fits N copies at once and the line gives pictures per second.
use imageworks::{Format, Options, Quality, fit};
use std::time::Instant;

fn main() {
    let mut args = std::env::args().skip(1).peekable();
    let (mut runs, mut options, mut files, mut batch) = (9, Options::default(), Vec::new(), 0);
    while let Some(arg) = args.next() {
        let mut value = || args.next().expect("a value after the flag");
        match arg.as_str() {
            "--runs" => runs = value().parse().expect("a count"),
            "--batch" => batch = value().parse().expect("a count"),
            "--format" => options.format = value().parse::<Format>().expect("a format"),
            "--quality" => options.quality = Quality::Fixed(value().parse().expect("a quality")),
            "--target" => options.quality = Quality::target(&value()).expect("a target"),
            "--box" => {
                let side = value().parse().expect("pixels");
                (options.max_width, options.max_height) = (side, side);
            }
            _ => files.push(arg),
        }
    }
    for file in files {
        let bytes = std::fs::read(&file).expect("a readable file");
        let fitted = fit(&bytes, &options).expect("a picture");
        let mut times: Vec<f64> = (0..runs)
            .map(|_| {
                let start = Instant::now();
                if batch > 0 {
                    use rayon::prelude::*;
                    (0..batch).into_par_iter().for_each(|_| {
                        std::hint::black_box(fit(&bytes, &options).expect("a picture"));
                    });
                } else {
                    std::hint::black_box(fit(&bytes, &options).expect("a picture"));
                }
                start.elapsed().as_secs_f64() * 1e3
            })
            .collect();
        times.sort_by(f64::total_cmp);
        if batch > 0 {
            println!(
                "{file}\tbatch of {batch}: {:.1} pictures/s",
                batch as f64 * 1e3 / times[times.len() / 2]
            );
            continue;
        }
        println!(
            "{file}\t{}x{}\t{} B\tmedian {:.1} ms\tbest {:.1} ms",
            fitted.width,
            fitted.height,
            fitted.bytes.len(),
            times[times.len() / 2],
            times[0]
        );
    }
}
