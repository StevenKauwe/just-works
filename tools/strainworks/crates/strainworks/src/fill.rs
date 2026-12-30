//! What is inside a print: solid walls and skins, and infill between them.
use crate::Error;
use crate::voxels::Voxels;
use serde::{Deserialize, Serialize};

/// How a part is filled when it is printed. What is thinner than its walls or skins together is solid.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Fill {
    /// How much of the inside is plastic: 0.15 is 15%, 1 is solid.
    pub infill: f64,
    /// How thick the solid walls are at its sides, in mm: lines times their width.
    pub walls: f64,
    /// How thick the solid skins are at its top and bottom, in mm: layers times their height.
    pub skins: f64,
}

/// What slicers do unless told otherwise, about: 15%, two lines, and five layers.
impl Default for Fill {
    fn default() -> Fill {
        Fill {
            infill: 0.15,
            walls: 0.85,
            skins: 1.0,
        }
    }
}

impl Fill {
    /// Plastic all through.
    pub const SOLID: Fill = Fill {
        infill: 1.0,
        walls: 0.0,
        skins: 0.0,
    };

    pub(crate) fn check(&self) -> Result<(), Error> {
        if !(0.0..=1.0).contains(&self.infill) {
            return Err(Error::new("the infill must be from 0 to 1 (0 to 100%)"));
        }
        if ![self.walls, self.skins]
            .iter()
            .all(|t| t.is_finite() && *t >= 0.0)
        {
            return Err(Error::new("walls and skins can't be thinner than nothing"));
        }
        if self.infill == 0.0 && (self.walls == 0.0 || self.skins == 0.0) {
            return Err(Error::new(
                "without infill, a part needs both walls and skins",
            ));
        }
        Ok(())
    }

    /// The stiffness of the infill as a share of solid plastic's: its density squared, the law of foams and lattices
    /// whose struts bend (Gibson and Ashby). Never quite nothing, so that the inside of a hollow part stays joined.
    pub(crate) fn stiffness(&self) -> f64 {
        self.infill.powi(2).max(1e-3)
    }
}

/// The lines up through a model that `Voxels` measures it by, and where each is inside it.
pub(crate) struct Columns {
    /// Lines along x and along y.
    pub count: [usize; 2],
    /// How far apart they are.
    pub step: [f64; 2],
    /// For each, by y and then x, from where to where it is inside, in boxes up from the lowest.
    pub spans: Vec<Vec<[f64; 2]>>,
}

/// How stiff each box is as a share of a solid one.
pub(crate) fn stiffness(voxels: &Voxels, columns: &Columns, fill: &Fill) -> Vec<f32> {
    use rayon::prelude::*;
    let soft = fill.stiffness();
    let skin = fill.skins / voxels.size[2];
    let [nx, ny] = columns.count;
    let lines = nx / voxels.dims[0];
    let step = columns.step[0].max(columns.step[1]);
    let layers: Vec<&[[u32; 3]]> = voxels.at.chunk_by(|a, b| a[2] == b[2]).collect();
    layers
        .par_iter()
        .flat_map_iter(|boxes| {
            let k = f64::from(boxes[0][2]);
            let inside: Vec<bool> = columns
                .spans
                .iter()
                .map(|s| s.iter().any(|[from, to]| (*from..*to).contains(&(k + 0.5))))
                .collect();
            let away = to_outside(&inside, nx, ny, columns.step);
            boxes.iter().map(move |at| {
                let mut stiff = 0.0;
                for n in 0..lines * lines {
                    let x = at[0] as usize * lines + n % lines;
                    let column = (at[1] as usize * lines + n / lines) * nx + x;
                    // How much of what this line stands for is within the walls. A line that is outside halfway up
                    // the box only grazes the part.
                    let wall = match inside[column] {
                        true => ((fill.walls - away[column]) / step + 1.0).clamp(0.0, 1.0),
                        false => 1.0,
                    };
                    for [from, to] in &columns.spans[column] {
                        let part = |a: f64, b: f64| (b.min(k + 1.0) - a.max(k)).max(0.0);
                        let all = part(*from, *to);
                        let skins = if to - from <= 2.0 * skin {
                            all
                        } else {
                            part(*from, from + skin) + part(to - skin, *to)
                        };
                        let solid = skins + (all - skins) * wall;
                        stiff += solid + (all - solid) * soft;
                    }
                }
                let stiff = stiff / (lines * lines) as f64;
                if stiff > 0.9999 { 1.0 } else { stiff as f32 }
            })
        })
        .collect()
}

/// For each place on a grid the distance to the nearest that is outside, or beyond the grid, middle to middle: exact,
/// one row and then one column at a time (Felzenszwalb and Huttenlocher).
fn to_outside(inside: &[bool], nx: usize, ny: usize, step: [f64; 2]) -> Vec<f64> {
    let mut far: Vec<f64> = inside
        .iter()
        .map(|&i| if i { f64::INFINITY } else { 0.0 })
        .collect();
    let mut row = Vec::new();
    for j in 0..ny {
        row.clear();
        row.extend_from_slice(&far[j * nx..][..nx]);
        far[j * nx..][..nx].copy_from_slice(&nearest(&row, step[0]));
    }
    for i in 0..nx {
        row.clear();
        row.extend((0..ny).map(|j| far[j * nx + i]));
        for (j, d) in nearest(&row, step[1]).into_iter().enumerate() {
            far[j * nx + i] = d;
        }
    }
    far.iter().map(|d| d.sqrt()).collect()
}

/// The least of `from[m]` and the square of the way from m, for each place; just beyond both ends it is 0.
fn nearest(from: &[f64], step: f64) -> Vec<f64> {
    let count = from.len();
    let value = |m: usize| match m {
        0 => 0.0,
        m if m == count + 1 => 0.0,
        m => from[m - 1] / (step * step),
    };
    // The parabolas that are lowest somewhere, and from where each is.
    let mut low: Vec<(usize, f64)> = vec![(0, f64::NEG_INFINITY)];
    for m in (1..count + 2).filter(|m| value(*m).is_finite()) {
        let start = loop {
            let &(p, begins) = low.last().expect("the first is never beaten everywhere");
            let (a, b) = (m as f64, p as f64);
            let meet = ((value(m) + a * a) - (value(p) + b * b)) / (2.0 * (a - b));
            if meet > begins {
                break meet;
            }
            low.pop();
        };
        low.push((m, start));
    }
    let mut n = 0;
    (1..=count)
        .map(|m| {
            while n + 1 < low.len() && low[n + 1].1 <= m as f64 {
                n += 1;
            }
            let p = low[n].0;
            ((m as f64 - p as f64).powi(2) + value(p)) * step * step
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parts::block;

    #[test]
    fn the_way_out_is_the_shortest() {
        let (nx, ny, step) = (13, 9, [0.5, 0.7]);
        let inside: Vec<bool> = (0..nx * ny).map(|n| (n * 7 + n / 5) % 11 != 0).collect();
        let quick = to_outside(&inside, nx, ny, step);
        for (n, quick) in quick.iter().enumerate() {
            let out = |i: i64, j: i64| {
                let on = (0..nx as i64).contains(&i) && (0..ny as i64).contains(&j);
                !on || !inside[j as usize * nx + i as usize]
            };
            let mut best = f64::INFINITY;
            for j in -1..=ny as i64 {
                for i in -1..=nx as i64 {
                    if out(i, j) {
                        let x = (i - (n % nx) as i64) as f64 * step[0];
                        let y = (j - (n / nx) as i64) as f64 * step[1];
                        best = best.min(x.hypot(y));
                    }
                }
            }
            assert!((quick - best).abs() < 1e-9, "{n}: {quick} and {best}");
        }
    }

    /// The plastic of a block's walls and skins, whether or not the boxes line up with them.
    #[test]
    fn walls_and_skins_are_as_thick_as_asked() {
        let fill = Fill {
            infill: 0.5,
            walls: 1.5,
            skins: 1.0,
        };
        for cell in [0.5, 1.0, 1.7] {
            let v = Voxels::new(&block([0.0; 3], [30.0, 20.0, 10.0]), cell, &fill).unwrap();
            let sum = v.stiff.iter().map(|&s| f64::from(s)).sum::<f64>();
            let got = sum * v.size.iter().product::<f64>();
            let core = 27.0 * 17.0 * 8.0;
            let want = 6000.0 - core * 0.75;
            assert!((got / want - 1.0).abs() < 0.02, "{cell}: {got} and {want}");
        }
        let solid = Voxels::new(&block([0.0; 3], [2.0, 20.0, 10.0]), 0.5, &fill).unwrap();
        assert!(
            solid.stiff.iter().all(|&s| s > 0.999),
            "thin parts are solid"
        );
    }
}
