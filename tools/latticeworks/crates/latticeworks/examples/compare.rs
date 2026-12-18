//! Native timing boundary for scripts/compare.py. Neither proof targets nor
//! expected assignments cross stdin. Exclude startup and pipe latency.
use latticeworks::{Limits, Model, solve};
use std::io::{Read, Write};
use std::time::Instant;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let limits = Limits {
        time_ms: Some(args.next().ok_or("time_ms")?.parse()?),
        threads: Some(args.next().ok_or("threads")?.parse()?),
        seed: args.next().ok_or("seed")?.parse()?,
        max_nodes: None,
    };
    let mut bytes = vec![];
    std::io::stdin().read_to_end(&mut bytes)?;
    let start = Instant::now();
    let model: Model = serde_json::from_slice(&bytes)?;
    let call = Instant::now();
    let result = solve(&model, limits)?;
    let solve_ns = call.elapsed().as_nanos();
    let output = serde_json::to_vec(&result)?;
    let request_ns = start.elapsed().as_nanos();
    eprintln!("{solve_ns} {request_ns}");
    std::io::stdout().write_all(&output)?;
    Ok(())
}
