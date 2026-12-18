//! A film frame painted on the GPU is the CPU's frame within BrushWorks' measured bar (its
//! `the_gpu_paints_what_the_cpu_paints`: at most 1 value in 10 000 differs, 1 in 100 000 by more than 5 levels).
//! The device is chosen for the whole process, so this test has a process of its own. Without a GPU (CI) it says
//! so and returns; run it on a machine with one before merging a change to the GPU path.
use cueworks::prelude::*;
use cueworks::{Choice, Film, Shot, render_frame, use_device};

fn shot(r: &mut Rec, t: f64, _lt: f64) {
    r.boil("ground");
    r.paint(
        "ground",
        &rect_pts(-60.0, -60.0, W + 120.0, H + 120.0),
        wash(rgb(0x1B2A5A)).no_ink(),
    );
    for (i, (key, c)) in [
        ("ring0", 0xD97757),
        ("ring1", 0xF0C27A),
        ("ring2", 0x6A9B7E),
        ("ring3", 0xB5652F),
    ]
    .into_iter()
    .enumerate()
    {
        r.boil(key);
        let a = t * 2.0 + i as f64 * std::f64::consts::FRAC_PI_2;
        r.paint(
            key,
            &ell_pts(
                W / 2.0 + 300.0 * a.cos(),
                H / 2.0 + 220.0 * a.sin(),
                140.0,
                140.0,
                32,
                0.0,
            ),
            wash(rgb(c)),
        );
    }
}

#[test]
fn the_gpu_paints_a_frame_the_cpu_paints() {
    let film = Film::new(
        "ring",
        2.0,
        vec![Shot::new(0.0, "ring", shot)],
        "/tmp/cueworks",
    );
    pollster::block_on(use_device(Choice::Cpu)).expect("the CPU");
    let cpu = render_frame(&film, 12, 1920, 1080).into_raw();
    if let Err(e) = pollster::block_on(use_device(Choice::Gpu)) {
        eprintln!("no GPU here: {e}");
        return;
    }
    let started = std::time::Instant::now();
    let gpu = render_frame(&film, 12, 1920, 1080).into_raw();
    eprintln!(
        "on {}: {:.3} s",
        cueworks::device(),
        started.elapsed().as_secs_f64()
    );
    let (mut diff, mut big, mut max) = (0usize, 0usize, 0u8);
    for (a, b) in cpu.iter().zip(&gpu) {
        let d = a.abs_diff(*b);
        diff += usize::from(d > 0);
        big += usize::from(d > 5);
        max = max.max(d);
    }
    eprintln!(
        "GPU vs CPU: {diff} of {} values differ, {big} by more than 5 levels, largest {max}",
        cpu.len()
    );
    assert!(
        diff * 10_000 <= cpu.len() && big * 100_000 <= cpu.len(),
        "{diff} values differ, {big} by more than 5 levels"
    );
}
