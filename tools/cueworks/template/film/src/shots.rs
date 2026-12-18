//! The starter film: one shot per section of the song. Shapes stand in a ring, one per beat of the bar (the gold one
//! is the downbeat's); the one for the current beat swells with it, the ring turns a step every beat, and the
//! ground changes colour with each section and brightens with the song's loudness. Replace it with your
//! storyboard's shots.

use cueworks::prelude::*;

use crate::TIMING;

/// The film: a shot for each section (they start in order, from 0).
pub fn film(title: &str, crate_dir: &str) -> Film {
    let shots = TIMING
        .sections
        .iter()
        .filter(|s| s.start < TIMING.duration)
        .map(|s| Shot::new(s.start, "section", section))
        .collect();
    Film::new(title, TIMING.duration, shots, crate_dir)
}

/// A colour for each section label: a section that comes back comes back in its colour.
fn ground_of(label: &str) -> Col {
    const GROUNDS: [Col; 4] = [rgb(0x1B2A5A), rgb(0x5A1B3A), rgb(0x1B5A4A), rgb(0x4A3A1B)];
    let i = label.bytes().map(usize::from).sum::<usize>() % GROUNDS.len();
    GROUNDS[i]
}

fn section(r: &mut Rec, t: f64, lt: f64) {
    let label = TIMING.section_at(t).map_or("A", |(_, s)| s.label.as_str());
    let energy = TIMING.energy_at(t);
    r.boil("ground");
    r.paint(
        "ground",
        &rect_pts(-60.0, -60.0, W + 120.0, H + 120.0),
        wash(mix(ground_of(label), pal::PAPER, 0.25 * energy)).no_ink(),
    );

    let meter = TIMING.meter.max(1) as usize;
    // which beat of the bar this is, 0 at the downbeat
    let bar = TIMING.bar_at(t);
    let in_bar = ((bar - bar.floor()) * meter as f64).floor() as usize % meter;
    let pulse = TIMING.pulse(t, 5.0);
    // the ring turns a sixteenth of a circle each beat, easing into place over the first half of the beat
    let turn = TIMING.step(t, 0.5, back_out) * TAU / 16.0;
    let (cx, cy, radius) = (W / 2.0, H / 2.0, 300.0);
    for i in 0..meter {
        let a = turn + TAU * i as f64 / meter as f64 - PI / 2.0;
        let (x, y) = (cx + radius * a.cos(), cy + radius * a.sin());
        let size = 70.0 + if i == in_bar { 90.0 * pulse } else { 0.0 };
        let colour = if i == 0 { rgb(0xF0C27A) } else { rgb(0xD97757) };
        r.boil(format!("shape{i}"));
        r.paint(
            "shape",
            &ell_pts(x, y, size, size, 32, 0.0),
            wash(colour).sw(sw_for(size)),
        );
    }
    // each section opens with a flash
    flash(r, 1.0 - lt / 0.4, pal::PAPER);
}
