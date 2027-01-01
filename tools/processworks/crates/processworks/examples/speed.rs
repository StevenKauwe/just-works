//! Times on this machine, one call at a time on one thread: `cargo run --release -p processworks --example speed`.
//! The README compares them with other libraries.

use processworks::{Flowsheet, flash, models};
use serde_json::Map;
use std::hint::black_box;
use std::time::Instant;

/// The best of twenty rounds.
fn time(what: &str, calls: u32, mut f: impl FnMut()) {
    let round = |_| {
        let start = Instant::now();
        (0..calls).for_each(|_| f());
        start.elapsed() / calls
    };
    let best = (0..20).map(round).min().unwrap_or_default();
    println!("{what:<52}{:>10.1} µs", best.as_secs_f64() * 1e6);
}

fn main() {
    let names = [
        "methane",
        "ethane",
        "propane",
        "n-butane",
        "n-pentane",
        "nitrogen",
    ];
    let z = [0.70, 0.10, 0.08, 0.06, 0.04, 0.02];
    let (t, p) = (250.0, 30e5);
    for kind in ["pr", "pc-saft", "gerg"] {
        let compounds = names.map(|n| processworks::compounds::find(n).expect("in the database"));
        let model = models::build(kind, compounds.to_vec(), Map::new()).expect("a model");
        let state = flash::tp(&*model, t, p, &z).expect("two phases");
        assert_eq!(state.phases.len(), 2);
        println!(
            "{kind}: {:.6} vapour, {:.3} J/mol",
            state.vapor_fraction(),
            state.h()
        );
        time("  flash at a temperature and a pressure", 200, || {
            black_box(flash::tp(&*model, t, black_box(p), &z).is_ok());
        });
        let h = state.h();
        time("  flash at a pressure and an enthalpy", 100, || {
            black_box(flash::ph(&*model, p, black_box(h), &z).is_ok());
        });
        time("  bubble point", 50, || {
            black_box(flash::tv(&*model, black_box(200.0), 0.0, &z).is_ok());
        });
    }
    for (name, text) in [
        (
            "two columns, 66 stages",
            include_str!("../../../examples/distillation.json"),
        ),
        (
            "benzene plant: 10 units, 2 recycles, 1 spec",
            include_str!("../../../examples/hydrodealkylation.json"),
        ),
    ] {
        let sheet = Flowsheet::parse(text).expect("an example");
        time(name, 2, || {
            black_box(sheet.solve(None, &|_| ()).is_ok());
        });
    }
}
