//! Plastic shrinks as it cools, and lines spread as they are laid. A test print tells the two apart, and a part made
//! larger by the first comes out the size it was drawn.
use crate::parts::{Triangle, block, prism};
use crate::{Error, Pair, Part};
use serde::{Deserialize, Serialize};

/// One size on a test print, as drawn and as measured with calipers once cold, in mm.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Size {
    pub what: What,
    pub drawn: f64,
    pub measured: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum What {
    /// Across the outside, along the bed. Lines that spread make it larger.
    Outside,
    /// Across a hole or a gap, along the bed. Lines that spread make it smaller.
    Inside,
    /// Up from the bed.
    Height,
}

/// What a test print says.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Shrinkage {
    /// How much smaller it came out: 0.003 is 0.3%. `None` where nothing was measured.
    pub along: Option<f64>,
    pub across: Option<f64>,
    /// How far each wall stands out beyond where it was drawn, in mm, whatever the size of the part. `None` without
    /// sizes both outside and inside (or of very different lengths) to tell it by.
    pub spread: Option<f64>,
    /// The most any measured size differs from what these say, in mm: the calipers' error, or a print that isn't
    /// even.
    pub off: f64,
    pub notes: Vec<String>,
}

impl Shrinkage {
    /// Work it out from sizes on a test print.
    pub fn from_sizes(sizes: &[Size]) -> Result<Shrinkage, Error> {
        for s in sizes {
            if !(s.drawn.is_finite() && s.measured.is_finite() && s.drawn > 0.0 && s.measured > 0.0)
            {
                return Err(Error::new("sizes must be more than 0 mm"));
            }
            if (s.measured / s.drawn - 1.0).abs() > 0.2 {
                return Err(Error::new(format!(
                    "drawn {} and measured {} are too far apart to be shrinkage: are they the same size?",
                    s.drawn, s.measured
                )));
            }
        }
        if sizes.is_empty() {
            return Err(Error::new("nothing was measured"));
        }
        let mut notes = Vec::new();
        // measured = (1 - shrink) drawn + 2 spread, for the outside, and - 2 spread for the inside. By least squares.
        let flat: Vec<(f64, f64, f64)> = sizes
            .iter()
            .filter(|s| s.what != What::Height)
            .map(|s| {
                (
                    s.drawn,
                    if s.what == What::Outside { 2.0 } else { -2.0 },
                    s.measured,
                )
            })
            .collect();
        let sum = |f: &dyn Fn(&(f64, f64, f64)) -> f64| flat.iter().map(f).sum::<f64>();
        let (dd, dk, kk) = (
            sum(&|s| s.0 * s.0),
            sum(&|s| s.0 * s.1),
            sum(&|s| s.1 * s.1),
        );
        let (dm, km) = (sum(&|s| s.0 * s.2), sum(&|s| s.1 * s.2));
        let apart = dd * kk - dk * dk;
        let (along, spread) = if flat.is_empty() {
            (None, None)
        } else if apart > 0.05 * dd * kk {
            (
                Some(1.0 - (dm * kk - km * dk) / apart),
                Some((km * dd - dm * dk) / apart),
            )
        } else {
            notes.push(
                "Only sizes of one kind were measured along the bed, so lines that spread look like less shrinkage: \
                 measure an outside and an inside."
                    .into(),
            );
            (Some(1.0 - dm / dd), None)
        };
        let up: Vec<&Size> = sizes.iter().filter(|s| s.what == What::Height).collect();
        let across = (!up.is_empty()).then(|| {
            let (dm, dd) = up.iter().fold((0.0, 0.0), |(dm, dd), s| {
                (dm + s.drawn * s.measured, dd + s.drawn * s.drawn)
            });
            1.0 - dm / dd
        });
        let off = sizes
            .iter()
            .map(|s| {
                let spread = 2.0 * spread.unwrap_or(0.0);
                let expected = match s.what {
                    What::Outside => s.drawn * (1.0 - along.unwrap_or(0.0)) + spread,
                    What::Inside => s.drawn * (1.0 - along.unwrap_or(0.0)) - spread,
                    What::Height => s.drawn * (1.0 - across.unwrap_or(0.0)),
                };
                (s.measured - expected).abs()
            })
            .fold(0.0, f64::max);
        if off > 0.1 {
            notes.push("The sizes don't agree with one another to 0.1 mm: measure again, or the print is uneven.".into());
        }
        if [along, across].into_iter().flatten().any(|s| s < -0.001) {
            notes.push("It came out larger than drawn: that is the printer's steps or flow, not shrinkage.".into());
        }
        Ok(Shrinkage {
            along,
            across,
            spread,
            off,
            notes,
        })
    }
}

/// What to multiply a part's x, y and z by so that it comes out as drawn.
pub fn factors(shrink: Pair) -> [f64; 3] {
    let up = |s: f64| 1.0 / (1.0 - s);
    [up(shrink.along), up(shrink.along), up(shrink.across)]
}

/// The sizes of the test print, in mm: a square ring, and a post on one corner of it.
pub const GAUGE: [(What, f64); 3] = [
    (What::Outside, 100.0),
    (What::Inside, 80.0),
    (What::Height, 40.0),
];

/// A test print: 100 mm outside, 80 mm inside, 40 mm high.
pub fn gauge() -> Part {
    let [out, hole, high] = GAUGE.map(|(_, size)| size);
    let low = (out - hole) / 2.0;
    let square = |a: f64, b: f64| [[a, a], [b, a], [b, b], [a, b]];
    let outer = square(0.0, out);
    let mut inner = square(low, out - low);
    // Clockwise, as a hole's outline goes: corner 0, then 3, 2 and 1.
    inner[1..].reverse();
    let ring = [0, 1, 2, 3].map(|i| {
        let next = (i + 1) % 4;
        let inside = |i: usize| 4 + (4 - i) % 4;
        [[i, next, inside(next)], [i, inside(next), inside(i)]]
    });
    let mut triangles: Vec<Triangle> = prism(&[&outer, &inner], 0.0, 6.0, &ring.concat());
    // The post starts inside the ring, and none of its sides lies in one of the ring's.
    triangles.extend(block([1.0, 1.0, 3.0], [low - 1.0, low - 1.0, high]));
    Part { triangles }
}

impl Part {
    /// The part with x, y and z multiplied, its middle staying where it is and its lowest point on its level.
    pub fn scaled(&self, by: [f64; 3]) -> Result<Part, Error> {
        if !by.iter().all(|f| (0.5..=2.0).contains(f)) {
            return Err(Error::new("a part can be scaled by 0.5 to 2, no more"));
        }
        let (min, max) = crate::voxels::bounds(&self.triangles);
        let still = [(min[0] + max[0]) / 2.0, (min[1] + max[1]) / 2.0, min[2]];
        let move_to = |p: [f64; 3]| std::array::from_fn(|k| still[k] + (p[k] - still[k]) * by[k]);
        Ok(Part {
            triangles: self.triangles.iter().map(|t| t.map(move_to)).collect(),
        })
    }

    /// Size along x, y and z.
    pub fn size(&self) -> [f64; 3] {
        let (min, max) = crate::voxels::bounds(&self.triangles);
        std::array::from_fn(|k| max[k] - min[k])
    }

    /// As the bytes of a binary STL.
    pub fn stl(&self) -> Vec<u8> {
        stl(
            self.triangles
                .iter()
                .map(|t| t.map(|p| p.map(|c| c as f32))),
            self.triangles.len(),
        )
    }
}

impl crate::Shape {
    /// As the bytes of a binary STL.
    pub fn stl(&self) -> Vec<u8> {
        let triangles = self.positions.as_chunks::<3>().0.as_chunks::<3>().0;
        stl(triangles.iter().copied(), triangles.len())
    }
}

/// A binary STL of `count` triangles.
fn stl(triangles: impl Iterator<Item = [[f32; 3]; 3]>, count: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(84 + count * 50);
    out.extend([0u8; 80]);
    out.extend((count as u32).to_le_bytes());
    for t in triangles {
        let [u, v]: [[f32; 3]; 2] = [1, 2].map(|n| std::array::from_fn(|k| t[n][k] - t[0][k]));
        let n: [f32; 3] = std::array::from_fn(|k| {
            u[(k + 1) % 3] * v[(k + 2) % 3] - u[(k + 2) % 3] * v[(k + 1) % 3]
        });
        let long = n
            .iter()
            .map(|c| c * c)
            .sum::<f32>()
            .sqrt()
            .max(f32::MIN_POSITIVE);
        for c in n
            .map(|c| c / long)
            .into_iter()
            .chain(t.into_iter().flatten())
        {
            out.extend(c.to_le_bytes());
        }
        out.extend([0, 0]);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn printed(shrink: f64, up: f64, spread: f64) -> Vec<Size> {
        GAUGE
            .iter()
            .map(|&(what, drawn)| Size {
                what,
                drawn,
                measured: match what {
                    What::Outside => drawn * (1.0 - shrink) + 2.0 * spread,
                    What::Inside => drawn * (1.0 - shrink) - 2.0 * spread,
                    What::Height => drawn * (1.0 - up),
                },
            })
            .collect()
    }

    #[test]
    fn a_test_print_tells_shrinkage_from_spread() {
        let s = Shrinkage::from_sizes(&printed(0.004, 0.002, 0.05)).unwrap();
        assert!((s.along.unwrap() - 0.004).abs() < 1e-12);
        assert!((s.across.unwrap() - 0.002).abs() < 1e-12);
        assert!((s.spread.unwrap() - 0.05).abs() < 1e-12);
        assert!(s.off < 1e-9 && s.notes.is_empty(), "{s:?}");
        // With the outside alone they can't be told apart, and it says so.
        let s = Shrinkage::from_sizes(&printed(0.004, 0.0, 0.05)[..1]).unwrap();
        assert!(
            (s.along.unwrap() - 0.003).abs() < 1e-12 && s.spread.is_none() && s.notes.len() == 1
        );
    }

    #[test]
    fn a_part_made_larger_shrinks_to_size() {
        let gauge = gauge();
        let shrink = Pair {
            along: 0.004,
            across: 0.002,
        };
        let larger = gauge.scaled(factors(shrink)).unwrap();
        let cold = larger.size();
        for (size, want) in [cold[0] * 0.996, cold[1] * 0.996, cold[2] * 0.998]
            .into_iter()
            .zip([100.0, 100.0, 40.0])
        {
            assert!((size - want).abs() < 1e-9, "{size}");
        }
    }

    #[test]
    fn the_test_print_is_sound() {
        let file = gauge().stl();
        let report = meshworks::Mesh::read(&file)
            .unwrap()
            .check(&meshworks::Options::default())
            .unwrap();
        assert_eq!(
            report.verdict,
            meshworks::Verdict::Good,
            "{:?}",
            report.findings
        );
        let volume = crate::parts::volume(gauge().triangles());
        assert!(
            (volume - (3600.0 * 6.0 + 64.0 * 37.0)).abs() < 1e-6,
            "{volume}"
        );
    }
}
