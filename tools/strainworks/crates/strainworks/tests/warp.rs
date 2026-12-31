//! Curling against the 33 kinds of ABS plate of Armillotta, Bellotti and Cavallaro, "Warpage of FDM parts: experimental
//! tests and analytic model" (2018), solid, printed in a chamber at 75 °C.
use strainworks::{Choice, Fill, Material, Options, Part, Triangle};

/// Length, width and height in mm, how high a layer is, and how far from flat two of each were.
const PLATES: [([f64; 3], f64, [f64; 2]); 33] = [
    ([20.0, 20.0, 1.5], 0.178, [0.21, 0.16]),
    ([20.0, 20.0, 1.5], 0.254, [0.2, 0.24]),
    ([20.0, 20.0, 3.5], 0.178, [0.23, 0.27]),
    ([20.0, 20.0, 3.5], 0.254, [0.27, 0.26]),
    ([20.0, 20.0, 5.5], 0.178, [0.17, 0.19]),
    ([20.0, 20.0, 5.5], 0.254, [0.24, 0.22]),
    ([60.0, 20.0, 1.5], 0.178, [0.27, 0.3]),
    ([60.0, 20.0, 1.5], 0.254, [0.36, 0.39]),
    ([60.0, 20.0, 3.5], 0.178, [0.34, 0.35]),
    ([60.0, 20.0, 3.5], 0.254, [0.46, 0.43]),
    ([60.0, 20.0, 5.5], 0.178, [0.28, 0.26]),
    ([60.0, 20.0, 5.5], 0.254, [0.4, 0.39]),
    ([100.0, 20.0, 1.5], 0.178, [0.56, 0.6]),
    ([100.0, 20.0, 1.5], 0.254, [0.61, 0.58]),
    ([100.0, 20.0, 3.5], 0.178, [0.55, 0.52]),
    ([100.0, 20.0, 3.5], 0.254, [0.69, 0.65]),
    ([100.0, 20.0, 5.5], 0.178, [0.5, 0.47]),
    ([100.0, 20.0, 5.5], 0.254, [0.64, 0.71]),
    ([140.0, 20.0, 1.5], 0.178, [0.91, 0.94]),
    ([140.0, 20.0, 1.5], 0.254, [0.93, 0.92]),
    ([140.0, 20.0, 3.5], 0.178, [0.82, 0.85]),
    ([140.0, 20.0, 3.5], 0.254, [1.02, 1.07]),
    ([140.0, 20.0, 5.5], 0.178, [0.71, 0.71]),
    ([140.0, 20.0, 5.5], 0.254, [0.97, 0.98]),
    ([60.0, 60.0, 1.5], 0.254, [0.37, 0.4]),
    ([60.0, 60.0, 3.5], 0.254, [0.51, 0.52]),
    ([60.0, 60.0, 5.5], 0.254, [0.47, 0.43]),
    ([100.0, 60.0, 1.5], 0.254, [0.58, 0.51]),
    ([100.0, 60.0, 3.5], 0.254, [0.7, 0.67]),
    ([100.0, 60.0, 5.5], 0.254, [0.65, 0.67]),
    ([140.0, 60.0, 1.5], 0.254, [1.06, 1.08]),
    ([140.0, 60.0, 3.5], 0.254, [1.0, 0.97]),
    ([140.0, 60.0, 5.5], 0.254, [0.91, 0.94]),
];

fn block([x, y, z]: [f64; 3]) -> Vec<Triangle> {
    let p = |n: usize| {
        [
            x * (n & 1) as f64,
            y * (n >> 1 & 1) as f64,
            z * (n >> 2) as f64,
        ]
    };
    [
        [0, 2, 3, 1],
        [4, 5, 7, 6],
        [0, 1, 5, 4],
        [2, 6, 7, 3],
        [0, 4, 6, 2],
        [1, 3, 7, 5],
    ]
    .iter()
    .flat_map(|q| [[q[0], q[1], q[2]], [q[0], q[2], q[3]]])
    .map(|t| t.map(p))
    .collect()
}

fn curls(size: [f64; 3], curl: f64, fill: &Fill, device: Choice) -> strainworks::Warped {
    let material = Material {
        curl: Some(curl),
        ..Material::named("pla").unwrap()
    };
    let options = Options {
        cell: Some((size[2] / 3.0).min(1.2)),
        ..Options::default()
    };
    let part = Part::new(block(size)).unwrap();
    pollster::block_on(part.warp(&material, fill, &options, device)).unwrap()
}

/// Even the shortest were this far from flat, on average, by how rough and grooved their tops are: a fit, like the curl
/// of `abs`, to all of them.
const ROUGH: f64 = 0.206;

#[test]
fn plates_curl_as_measured() {
    let abs = Material::named("abs").unwrap().curl.unwrap();
    let (mut squares, mut worst) = (0.0, 0.0f64);
    for (size, layer, got) in PLATES {
        let measured = (got[0] + got[1]) / 2.0;
        let told = curls(size, abs, &Fill::SOLID, Choice::Auto).report.rises + ROUGH;
        println!("{size:?} in layers of {layer}: {measured:.2} mm, told {told:.2}");
        squares += (told - measured).powi(2);
        worst = worst.max((told - measured).abs());
    }
    let off = (squares / PLATES.len() as f64).sqrt();
    println!("off by {off:.3} mm (root mean square), {worst:.2} at worst");
    assert!(off < 0.08 && worst < 0.17, "{off} {worst}");
}

/// PLA plates 40 mm wide on an open printer, from Budinoff, Sun and McMains, "Comparison of real-time geometric
/// analyses to predict warping deformation in fused filament fabrication" (2020): the line through their thin ones at
/// each length, and "a slope of nearly zero" with length for the thick.
#[test]
fn pla_curls_as_measured() {
    let pla = Material::named("pla").unwrap().curl.unwrap();
    let rises = |long, high| {
        curls([long, 40.0, high], pla, &Fill::default(), Choice::Auto)
            .report
            .rises
    };
    for (long, measured) in [(140.0, 0.60), (170.0, 0.93)] {
        let told = rises(long, 3.5);
        println!("{long} mm long: {measured} mm, told {told:.2}");
        assert!((told / measured - 1.0).abs() < 0.12, "{told}");
    }
    let (thin, thick) = (rises(170.0, 3.5), rises(170.0, 15.0));
    println!("15 mm high: {thick:.2}");
    assert!(thick < 0.45 * thin, "{thick}");
}

#[test]
fn the_gpu_and_the_cpu_agree() {
    if let Err(why) = pollster::block_on(jw_device::gpu()) {
        eprintln!("no GPU here: {why}");
        return;
    }
    let [cpu, gpu] = [Choice::Cpu, Choice::Gpu]
        .map(|device| curls([80.0, 30.0, 4.0], 3e-4, &Fill::default(), device).report);
    println!("{} {}", cpu.rises, gpu.rises);
    assert!((gpu.rises / cpu.rises - 1.0).abs() < 2e-3);
}

/// Every corner of a plate rises alike, its middle lies on the table, and so does a second plate beside it.
#[test]
fn each_piece_lies_on_the_table() {
    let mut two = block([60.0, 20.0, 3.0]);
    two.extend(
        block([40.0, 20.0, 3.0])
            .iter()
            .map(|t| t.map(|[x, y, z]| [x + 70.0, y, z])),
    );
    let part = Part::new(two).unwrap();
    let options = Options {
        cell: Some(1.0),
        ..Options::default()
    };
    let warped = pollster::block_on(part.warp(
        &Material::named("pla").unwrap(),
        &Fill::SOLID,
        &options,
        Choice::Cpu,
    ))
    .unwrap();
    let corners = &warped.report.corners;
    assert_eq!(corners.len(), 8, "{corners:?}");
    for (four, size) in corners.chunks(4).zip([60.0f64, 40.0]) {
        let want = 2.4e-4 * (size * size + 400.0) / 8.0;
        for c in four {
            assert!((c.rises / want - 1.0).abs() < 0.03, "{c:?}, {want}");
        }
    }
    let shape = warped.shape(part.triangles(), 1.0);
    let low = shape
        .positions
        .iter()
        .skip(2)
        .step_by(3)
        .copied()
        .fold(f32::INFINITY, f32::min);
    assert!(low.abs() < 2e-3, "{low}");
}

/// The bar's ends tell the curl that made them rise.
#[test]
fn the_bar_tells_the_curl() {
    let bars = strainworks::bars();
    let lying = Part::new(
        (bars.triangles().iter())
            .filter(|t| t.iter().all(|p| p[1] < 14.0))
            .copied()
            .collect(),
    )
    .unwrap();
    let pla = Material::named("pla").unwrap();
    let options = Options {
        cells: 30_000,
        ..Options::default()
    };
    let warped =
        pollster::block_on(lying.warp(&pla, &Fill::SOLID, &options, Choice::Auto)).unwrap();
    let own = pla.curled(warped.report.rises).unwrap();
    println!(
        "ends rise {:.3} mm, curl {:.2e}",
        warped.report.rises,
        own.curl.unwrap()
    );
    assert!((own.curl.unwrap() / pla.curl.unwrap() - 1.0).abs() < 0.05);
    assert!(pla.curled(40.0).is_err());
    let tpu = Material::named("tpu").unwrap();
    let unknown = pollster::block_on(lying.warp(&tpu, &Fill::SOLID, &options, Choice::Auto));
    assert!(unknown.is_err_and(|e| e.to_string().contains("not known")));
}
