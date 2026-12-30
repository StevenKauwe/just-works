//! How long a check takes: `just meshworks bench` on a made-up bumpy ball of about a million triangles, or on the
//! files given.
use meshworks::{Mesh, Options};
use std::time::Instant;

#[path = "../tests/made/mod.rs"]
mod made;

fn main() {
    let mut files: Vec<(String, Vec<u8>)> = std::env::args()
        .skip(1)
        .map(|f| (f.clone(), std::fs::read(&f).expect("a file to read")))
        .collect();
    if files.is_empty() {
        files.push((
            "bumpy ball".into(),
            made::stl(&made::bumpy(50.0, 500, 1000)),
        ));
    }
    for (name, bytes) in files {
        let mut best = [f64::INFINITY; 2];
        let mut said = String::new();
        for _ in 0..5 {
            let start = Instant::now();
            let mesh = Mesh::read(&bytes).expect("a model");
            let read = start.elapsed().as_secs_f64();
            let report = mesh.check(&Options::default()).expect("a report");
            let checked = start.elapsed().as_secs_f64() - read;
            best = [best[0].min(read), best[1].min(checked)];
            said = format!(
                "{} triangles, {} layers, {} findings",
                report.mesh.triangles,
                report.layers,
                report.findings.len() + report.omitted
            );
        }
        println!(
            "{name}: {said}; read in {:.0} ms, checked in {:.0} ms (best of 5, {} threads)",
            best[0] * 1e3,
            best[1] * 1e3,
            rayon::current_num_threads()
        );
    }
}
