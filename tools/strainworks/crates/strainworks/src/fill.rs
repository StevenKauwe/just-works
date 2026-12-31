//! What is inside a print: solid walls and skins, and infill between them.
use crate::Error;
use crate::voxels::Voxels;
use serde::{Deserialize, Serialize};

/// The way the lines of the infill run, as slicers call it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Pattern {
    /// Upright walls that cross at right angles, at 45° to x and y.
    Grid,
    /// Upright walls three ways, 60° apart.
    Triangles,
    /// Three ways as well, leaning so that they make cubes that stand on a corner.
    Cubic,
    /// The same cubes, twice as large again and again the further they are from the surface.
    AdaptiveCubic,
    /// Curved sheets, about as stiff every way. Also the one to take for a pattern that isn't here.
    #[default]
    Gyroid,
}

impl Pattern {
    pub const NAMES: [&str; 5] = ["grid", "triangles", "cubic", "adaptive-cubic", "gyroid"];

    /// Which way each of its families of walls faces.
    fn faces(self) -> Vec<[f64; 3]> {
        let around = |ways: u32, first: f64, turn: f64, up: f64| {
            (0..ways)
                .map(|n| {
                    let angle = (first + turn * f64::from(n)).to_radians();
                    let flat = (1.0 - up * up).sqrt();
                    [flat * angle.cos(), flat * angle.sin(), up]
                })
                .collect()
        };
        match self {
            Pattern::Grid => around(2, 45.0, 90.0, 0.0),
            Pattern::Triangles => around(3, 45.0, 60.0, 0.0),
            Pattern::Cubic => around(3, 15.0, 120.0, 1.0 / 3f64.sqrt()),
            Pattern::AdaptiveCubic => around(3, 90.0, 120.0, 1.0 / 3f64.sqrt()),
            Pattern::Gyroid => Vec::new(),
        }
    }
}

impl std::str::FromStr for Pattern {
    type Err = Error;
    fn from_str(name: &str) -> Result<Pattern, Error> {
        Ok(match name {
            "grid" => Pattern::Grid,
            "triangles" => Pattern::Triangles,
            "cubic" => Pattern::Cubic,
            "adaptive-cubic" => Pattern::AdaptiveCubic,
            "gyroid" => Pattern::Gyroid,
            _ => {
                return Err(Error::new(format!(
                    "no infill pattern \"{name}\": there are {}",
                    Pattern::NAMES.join(", ")
                )));
            }
        })
    }
}

/// How a part is filled when it is printed. What is thinner than its walls or skins together is solid.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Fill {
    /// How much of the inside is plastic: 0.15 is 15%, 1 is solid. The figure set in the slicer: adaptive cubic is
    /// thinner than that, even at the surface.
    pub infill: f64,
    pub pattern: Pattern,
    /// How thick the solid walls are at its sides, in mm: lines times their width.
    pub walls: f64,
    /// How thick the solid skins are at its top and bottom, in mm: layers times their height.
    pub skins: f64,
    /// How wide a printed line is, in mm.
    pub line: f64,
    /// How high a layer is, in mm.
    pub layer: f64,
}

/// How much of the first layer over infill is lost: it is printed in the air between the lines, and its own lines hang
/// apart. The one figure that fits the bent beams of Porter and others (2019), with 5 to 70% infill.
const HANGING: f64 = 0.8;
/// The further the lines hang, the more of the layer above is lost as well: all of it where they hang this far from what
/// they rest on, in mm. From the same beams.
const WIDE: f64 = 16.5;
/// In how many steps that is told, from nothing to as far as the infill lets them hang.
const STEPS: u32 = 4;

/// What slicers do unless told otherwise, about: 15%, two lines, and five layers.
impl Default for Fill {
    fn default() -> Fill {
        Fill {
            infill: 0.15,
            pattern: Pattern::Gyroid,
            walls: 0.85,
            skins: 1.0,
            line: 0.45,
            layer: 0.2,
        }
    }
}

fn soft(dense: f64) -> f64 {
    dense.powi(2).max(1e-3)
}

impl Fill {
    /// Plastic all through.
    pub const SOLID: Fill = Fill {
        infill: 1.0,
        pattern: Pattern::Gyroid,
        walls: 0.0,
        skins: 0.0,
        line: 0.45,
        layer: 0.2,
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
        if ![self.line, self.layer]
            .iter()
            .all(|t| (0.01..=10.0).contains(t))
        {
            return Err(Error::new(
                "lines and layers must be from 0.01 to 10 mm thick",
            ));
        }
        if self.infill == 0.0 && (self.walls == 0.0 || self.skins == 0.0) {
            return Err(Error::new(
                "without infill, a part needs both walls and skins",
            ));
        }
        Ok(())
    }

    /// How much of the inside is plastic where that is most. Slicers draw adaptive cubic with its walls three line widths
    /// apart over the infill that was asked for, and leave out that the walls lean and that lines have round sides.
    pub(crate) fn dense(&self) -> f64 {
        if self.pattern != Pattern::AdaptiveCubic || self.infill >= 1.0 {
            return self.infill;
        }
        let round = 1.0 - (1.0 - std::f64::consts::FRAC_PI_4) * (self.layer / self.line).min(1.0);
        self.infill * (2f64 / 3.0).sqrt() * round
    }

    /// The stiffness of the infill as a share of solid plastic's: its density squared, the law of foams and lattices
    /// whose struts bend (Gibson and Ashby). Never quite nothing, so that the inside of a hollow part stays joined.
    pub(crate) fn stiffness(&self) -> f64 {
        soft(self.dense())
    }

    /// How much of solid plastic and of the [`Fill::pattern`] make infill with only `part` of the walls: as stiff in its
    /// walls as there are of them, and otherwise by the square law. The first may be a little less than nothing.
    pub(crate) fn thinner(&self, part: f64) -> [f64; 2] {
        let walls = |dense: f64| (1.0 - soft(dense)) * dense;
        let (all, own) = (self.dense(), self.dense() * part);
        if all == 0.0 {
            return [0.0, 1.0];
        }
        let share = walls(own) / walls(all);
        [soft(own) - share * soft(all), share]
    }

    /// The infill's stiffness against strain, where solid plastic's is `solid`, or nothing where it is only
    /// [`Fill::stiffness`] times as stiff. Each family of walls is stiff in its own plane and does nothing across it: thin
    /// honeycombs are so. The fuller, the more the walls hold each other, and at 100% it is solid.
    pub(crate) fn pattern(&self, solid: &[[f64; 6]; 6]) -> Option<[[f64; 6]; 6]> {
        let faces = self.pattern.faces();
        if faces.is_empty() || self.infill >= 1.0 {
            return None;
        }
        let soft = self.stiffness();
        let mut all = solid.map(|row| row.map(|c| c * soft));
        let share = (1.0 - soft) * self.dense() / faces.len() as f64;
        for face in &faces {
            // The strains that a wall's neighbours don't hinder: stretching and sliding across its own thickness.
            let free: [[f64; 6]; 3] =
                std::array::from_fn(|axis| crate::element::column(*face, axis));
            let pull: [[f64; 6]; 3] = free.map(|f| {
                std::array::from_fn(|r| solid[r].iter().zip(&f).map(|(c, f)| c * f).sum())
            });
            let across: Vec<f64> = (0..9)
                .map(|n| (0..6).map(|r| free[n / 3][r] * pull[n % 3][r]).sum())
                .collect();
            let give = crate::dense::inverse(across, 3).expect("solid plastic is stiff");
            for r in 0..6 {
                for c in 0..6 {
                    let lost: f64 = (0..9)
                        .map(|n| pull[n / 3][r] * give[n] * pull[n % 3][c])
                        .sum();
                    all[r][c] += share * (solid[r][c] - lost);
                }
            }
        }
        Some(all)
    }

    /// How far a line printed over the infill hangs before it meets the next below, halved, in mm. Half of the infill's
    /// lines run each way, so they are twice as far apart as if all were side by side.
    fn hangs(&self) -> f64 {
        self.line / self.dense()
    }

    /// What a box half wall and half infill has for stiffness; less when the walls or skins are thinner than a box.
    pub(crate) fn wall(&self, size: [f64; 3]) -> f64 {
        let part = (self.walls / size[0].max(size[1])).min(self.skins / size[2]);
        let soft = self.stiffness();
        soft + (1.0 - soft) * 0.5 * part.min(1.0) * 0.98
    }
}

/// How much of the walls of adaptive cubic infill there are in each box, next to where they are all there.
///
/// Slicers cut the space around a part's middle into eight cubes that stand on a corner, and each cube that the part's
/// surface runs through into eight again, down to the smallest. A cube's own cuts are the infill's walls. So the walls
/// of the smallest cubes are half of all, of those twice as large a quarter, and so on.
pub(crate) fn adaptive(voxels: &Voxels, fill: &Fill) -> Vec<f64> {
    use rayon::prelude::*;
    use std::collections::HashSet;
    let faces = Pattern::AdaptiveCubic.faces();
    let (dims, size) = (voxels.dims, voxels.size);
    // In the smallest cubes, from the middle of the part.
    let least = 2.0 * 3.0 * fill.line / fill.infill;
    let cube = |at: [f64; 3]| -> [i32; 3] {
        let from: [f64; 3] = std::array::from_fn(|k| (at[k] - dims[k] as f64 / 2.0) * size[k]);
        std::array::from_fn(|n| {
            let along: f64 = faces[n].iter().zip(from).map(|(f, x)| f * x).sum();
            (along / least).floor() as i32
        })
    };
    let there = |at: [i64; 3]| {
        let on = (0..3).all(|k| (0..dims[k] as i64).contains(&at[k]));
        let key = |[i, j, k]: [u32; 3]| (k, j, i);
        on && (voxels.at)
            .binary_search_by_key(&key(at.map(|a| a as u32)), |a| key(*a))
            .is_ok()
    };
    // The cubes that the outer faces of the outermost boxes have a corner in.
    let mut cut: HashSet<[i32; 3]> = voxels
        .at
        .par_iter()
        .flat_map_iter(|at| {
            let faces = (0..6).filter(|face| {
                let mut next = at.map(i64::from);
                next[face / 2] += (face % 2) as i64 * 2 - 1;
                !there(next)
            });
            let corners = faces.flat_map(|face| {
                (0..4).map(move |corner| {
                    let mut p = at.map(f64::from);
                    p[face / 2] += (face % 2) as f64;
                    p[(face / 2 + 1) % 3] += f64::from(corner & 1);
                    p[(face / 2 + 2) % 3] += f64::from(corner >> 1);
                    p
                })
            });
            corners.map(cube).collect::<Vec<_>>()
        })
        .collect();
    let mut own: Vec<[i32; 3]> = (voxels.at.par_iter())
        .map(|at| cube(at.map(|a| f64::from(a) + 0.5)))
        .collect();
    let mut all = vec![0.0; own.len()];
    let across = (0..3)
        .map(|k| (dims[k] as f64 * size[k]).powi(2))
        .sum::<f64>()
        .sqrt();
    let (mut walls, mut wide) = (0.5, least);
    while wide < across {
        for (all, own) in all.iter_mut().zip(&own) {
            if cut.contains(own) {
                *all += walls;
            }
        }
        cut = cut.iter().map(|c| c.map(|n| n >> 1)).collect();
        own.par_iter_mut().for_each(|c| *c = c.map(|n| n >> 1));
        walls /= 2.0;
        wide *= 2.0;
    }
    // Every larger one reaches out of the part.
    all.iter().map(|all| all + 2.0 * walls).collect()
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

/// How full each box is of solid plastic, and of infill.
pub(crate) fn parts(voxels: &Voxels, columns: &Columns, fill: &Fill) -> Vec<[f32; 2]> {
    use rayon::prelude::*;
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
            // How far lines hang at each place: no further than to the next of the infill's, nor than the hollow is
            // wide there. They run at 45°, so a hollow is √2 times as wide for them.
            let far = fill.hangs().min(WIDE);
            let mut hang = vec![0.0; away.len()];
            for step in 1..=STEPS {
                let hangs = far * f64::from(step) / f64::from(STEPS);
                let half = hangs / 2f64.sqrt();
                let not: Vec<bool> = away.iter().map(|a| a - fill.walls < half).collect();
                let near = to_place(&not, nx, ny, columns.step);
                for (hang, near) in hang.iter_mut().zip(near) {
                    if near <= half {
                        *hang = hangs;
                    }
                }
            }
            let hanging = move |column: usize| {
                let first = HANGING * fill.hangs().min(1.0);
                (first + hang[column] / WIDE) * fill.layer / voxels.size[2]
            };
            boxes.iter().map(move |at| {
                let (mut sound, mut soft) = (0.0, 0.0);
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
                            let under = (to - skin + hanging(column) * (1.0 - wall)).min(*to);
                            part(*from, from + skin) + part(under, *to)
                        };
                        let solid = skins + (all - skins) * wall;
                        sound += solid;
                        soft += all - solid;
                    }
                }
                let [sound, soft] = [sound, soft].map(|v| v / (lines * lines) as f64);
                if sound > 0.9999 {
                    [1.0, 0.0]
                } else {
                    [sound as f32, soft as f32]
                }
            })
        })
        .collect()
}

/// For each place on a grid the distance to the nearest that is outside, or beyond the grid, middle to middle: exact,
/// one row and then one column at a time (Felzenszwalb and Huttenlocher).
fn to_outside(inside: &[bool], nx: usize, ny: usize, step: [f64; 2]) -> Vec<f64> {
    distances(inside, nx, ny, step, 0.0)
}

/// The same, but beyond the grid there is nothing to be near to.
fn to_place(not: &[bool], nx: usize, ny: usize, step: [f64; 2]) -> Vec<f64> {
    distances(not, nx, ny, step, f64::INFINITY)
}

/// To the nearest place that is not `inside`, with what is `beyond` the grid's edges.
fn distances(inside: &[bool], nx: usize, ny: usize, step: [f64; 2], beyond: f64) -> Vec<f64> {
    let mut far: Vec<f64> = inside
        .iter()
        .map(|&i| if i { f64::INFINITY } else { 0.0 })
        .collect();
    let mut row = Vec::new();
    for j in 0..ny {
        row.clear();
        row.extend_from_slice(&far[j * nx..][..nx]);
        far[j * nx..][..nx].copy_from_slice(&nearest(&row, step[0], beyond));
    }
    for i in 0..nx {
        row.clear();
        row.extend((0..ny).map(|j| far[j * nx + i]));
        for (j, d) in nearest(&row, step[1], beyond).into_iter().enumerate() {
            far[j * nx + i] = d;
        }
    }
    far.iter().map(|d| d.sqrt()).collect()
}

/// The least of `from[m]` and the square of the way from m, for each place; just beyond both ends it is `beyond`.
fn nearest(from: &[f64], step: f64, beyond: f64) -> Vec<f64> {
    let count = from.len();
    let value = |m: usize| match m {
        0 => beyond,
        m if m == count + 1 => beyond,
        m => from[m - 1] / (step * step),
    };
    // The parabolas that are lowest somewhere, and from where each is.
    let mut low: Vec<(usize, f64)> = Vec::new();
    for m in (0..count + 2).filter(|m| value(*m).is_finite()) {
        let start = loop {
            let Some(&(p, begins)) = low.last() else {
                break f64::NEG_INFINITY;
            };
            let (a, b) = (m as f64, p as f64);
            let meet = ((value(m) + a * a) - (value(p) + b * b)) / (2.0 * (a - b));
            if meet > begins {
                break meet;
            }
            low.pop();
        };
        low.push((m, start));
    }
    if low.is_empty() {
        return vec![f64::INFINITY; count];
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

    /// Young's modulus along x and z of thin infill, next to solid plastic's.
    fn young(pattern: Pattern, infill: f64) -> [f64; 2] {
        let pla = crate::Material::named("pla").unwrap();
        let fill = Fill {
            infill,
            pattern,
            ..Fill::default()
        };
        let of = |c: &[[f64; 6]; 6]| {
            let flex = crate::dense::inverse(c.concat(), 6).unwrap();
            [1.0 / flex[0], 1.0 / flex[14]]
        };
        let solid = pla.stiffness();
        let (all, own) = (of(&solid), of(&fill.pattern(&solid).unwrap()));
        [own[0] / all[0], own[1] / all[1]]
    }

    /// Gibson and Ashby's honeycombs: along its own height each is stiff as its share of plastic; pulled from the side,
    /// triangles are a third of that, and squares pulled from corner to corner fold.
    #[test]
    fn patterns_are_as_stiff_as_honeycombs() {
        let thin = 0.02;
        // What every infill is given.
        let soft = 1e-3;
        let [side, up] = young(Pattern::Triangles, thin);
        assert!((side / (thin / 3.0 + soft) - 1.0).abs() < 0.08, "{side}");
        assert!((up / (thin + soft) - 1.0).abs() < 0.03, "{up}");
        let [side, up] = young(Pattern::Grid, thin);
        assert!(side < thin / 10.0, "{side}");
        assert!((up / (thin + soft) - 1.0).abs() < 0.03, "{up}");
        let [side, up] = young(Pattern::Cubic, thin);
        assert!(side > thin / 5.0 && up > thin / 5.0, "{side} {up}");
        for pattern in [Pattern::Grid, Pattern::Triangles, Pattern::Cubic] {
            assert!(young(pattern, 0.999).iter().all(|y| (y - 1.0).abs() < 0.01));
        }
    }

    /// Infill of adaptive cubic next to plain cubic's, as Bambu Studio 2 draws them: the width times the length of its
    /// lines, summed over all layers. (1 to 8% more than here: it also lays bits of line along the walls to hold on to.)
    #[test]
    fn adaptive_cubic_is_as_thin_as_the_slicer_makes_it() {
        for (size, want) in [
            ([100.0, 80.0, 60.0], [0.710, 0.561]),
            ([40.0, 40.0, 40.0], [0.744, 0.655]),
            ([200.0, 24.0, 24.0], [0.750, 0.693]),
            ([120.0, 30.0, 90.0], [0.723, 0.572]),
        ] {
            for (infill, want) in [0.15, 0.3].into_iter().zip(want) {
                let fill = Fill {
                    infill,
                    pattern: Pattern::AdaptiveCubic,
                    ..Fill::default()
                };
                let v = Voxels::new(&block([0.0; 3], size), 1.0, &fill).unwrap();
                let part = adaptive(&v, &fill);
                // Those that are infill, by the walls and skins there are.
                let own: Vec<f64> = (v.at.iter().zip(&part))
                    .filter(|(at, _)| (0..3).all(|k| (1..v.dims[k] as u32 - 1).contains(&at[k])))
                    .map(|(_, part)| *part)
                    .collect();
                let got = own.iter().sum::<f64>() / own.len() as f64 * fill.dense() / infill;
                println!("{size:?} {infill}: {got:.3}, sliced {want}");
                assert!(
                    (got / want - 1.0).abs() < 0.09,
                    "{size:?} {infill}: {got}, {want}"
                );
            }
        }
    }

    /// With all of the walls the pattern is itself, and with fewer it is stiff as one of that density.
    #[test]
    fn thinner_infill_is_softer() {
        let pla = crate::Material::named("pla").unwrap().stiffness();
        let fill = |infill| Fill {
            infill,
            pattern: Pattern::Cubic,
            ..Fill::default()
        };
        assert_eq!(fill(0.2).thinner(1.0), [0.0, 1.0]);
        let (all, half) = (
            fill(0.2).pattern(&pla).unwrap(),
            fill(0.1).pattern(&pla).unwrap(),
        );
        let [solid, own] = fill(0.2).thinner(0.5);
        for r in 0..6 {
            for c in 0..6 {
                let got = solid * pla[r][c] + own * all[r][c];
                assert!(
                    (got - half[r][c]).abs() < 1e-9 * pla[0][0],
                    "{got} and {}",
                    half[r][c]
                );
            }
        }
    }

    /// The plastic of a block's walls and skins, whether or not the boxes line up with them.
    #[test]
    fn walls_and_skins_are_as_thick_as_asked() {
        let fill = Fill {
            infill: 0.5,
            walls: 1.5,
            skins: 1.0,
            ..Fill::default()
        };
        let lost = (HANGING * 0.9 + 0.9 / WIDE) * fill.layer;
        for cell in [0.5, 1.0, 1.7] {
            let v = Voxels::new(&block([0.0; 3], [30.0, 20.0, 10.0]), cell, &fill).unwrap();
            let sum = (0..v.at.len())
                .map(|e| f64::from(v.kind(e) * v.full[e]))
                .sum::<f64>();
            let got = sum * v.size.iter().product::<f64>();
            let core = 27.0 * 17.0 * 8.0;
            let want = 6000.0 - (core + 27.0 * 17.0 * lost) * 0.75;
            assert!((got / want - 1.0).abs() < 0.02, "{cell}: {got} and {want}");
        }
        let solid = Voxels::new(&block([0.0; 3], [2.0, 20.0, 10.0]), 0.5, &fill).unwrap();
        assert!(
            solid.stiff.iter().all(|&[s, _]| s > 0.999),
            "thin parts are solid"
        );
    }
}
