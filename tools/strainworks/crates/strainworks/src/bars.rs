//! The figures of your own plastic, from two printed bars, a clamp, a ruler and some weights.
use crate::parts::{Triangle, block};
use crate::strip::Strip;
use crate::{Error, Material, Part};
use serde::{Deserialize, Serialize};

/// The bars, in mm: how far from the edge of the table the weight hangs, how wide they are and how thick.
pub const BAR: [f64; 3] = [80.0, 12.0, 4.0];
/// How much of a bar is clamped down, and how much is left beyond the weight.
const ENDS: [f64; 2] = [30.0, 8.0];
/// A bar that is bent breaks later than one that is pulled: its surface gives, and what lies deeper takes over. By
/// this much, going by a data sheet that gives both: 76 and 39 MPa along the layers of PLA, 68 and 35 across them.
const BENT: f64 = 2.0;
/// The length and width of the bar that is printed lying down.
const LYING: [f64; 2] = [ENDS[0] + BAR[0] + ENDS[1], BAR[1]];
/// N to a kilogram.
const WEIGHT: f64 = 9.80665;

/// What a bar did, clamped to the edge of a table with a weight hung in its groove.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Hung {
    /// A weight it holds easily, in kilograms.
    pub kg: f64,
    /// How far down that brings the groove, in mm.
    pub sag: f64,
    /// The weight it broke or gave way under, if it was tried.
    #[serde(default)]
    pub breaks: Option<f64>,
}

/// Two bars to print solid: one lying down, one standing up.
pub fn bars() -> Part {
    let [reach, wide, thick] = BAR;
    let long = ENDS[0] + reach + ENDS[1];
    // Low ridges: one where the table ends, and two with the groove for the string between them.
    let bar = |place: &dyn Fn([f64; 3]) -> [f64; 3]| -> Vec<Triangle> {
        let ridge = |from: f64, to: f64| ([from, 0.5, thick - 1.0], [to, wide - 0.5, thick + 0.6]);
        let hung = ENDS[0] + reach;
        [
            ([0.0; 3], [long, wide, thick]),
            ridge(ENDS[0] - 1.5, ENDS[0]),
            ridge(hung - 2.5, hung - 1.0),
            ridge(hung + 1.0, hung + 2.5),
        ]
        .into_iter()
        .flat_map(|(a, b)| block(a, b))
        .map(|t| t.map(place))
        .collect()
    };
    let mut triangles = bar(&|p| p);
    triangles.extend(bar(&|[x, y, z]| [y, z + wide + 15.0, x]));
    Part { triangles }
}

impl Material {
    /// This plastic with your own figures in place of its own, from the bar that was printed `lying` down (along the
    /// layers), the one `standing` up (across them), or both.
    pub fn measured(&self, lying: Option<Hung>, standing: Option<Hung>) -> Result<Material, Error> {
        let mut own = self.clone();
        if lying.is_none() && standing.is_none() {
            return Err(Error::new("nothing was measured"));
        }
        // What the plastic takes again and again stays the share it was of what it takes once.
        let share = |often: f64, once: f64| often / once;
        if let Some(hung) = lying {
            let often = share(self.strain_often.along, self.strain_once.along);
            let (young, once) = hung.read(self.young.along)?;
            own.young.along = young;
            if let Some(once) = once {
                own.strain_once.along = once;
                own.strain_often.along = once * often;
            }
        }
        if let Some(hung) = standing {
            let often = share(self.strain_often.across, self.strain_once.across);
            let (young, once) = hung.read(self.young.across)?;
            own.young.across = young;
            if let Some(once) = once {
                own.strain_once.across = once;
                own.strain_often.across = once * often;
            }
        }
        // It can't break before it gives.
        if let Some(last) = &mut own.strain_break {
            last.along = last.along.max(own.strain_once.along);
            last.across = last.across.max(own.strain_once.across);
        }
        own.name = format!("{} (measured)", self.name);
        own.source = format!(
            "test bars: {}; the rest: {}",
            [(lying, "lying"), (standing, "standing")]
                .into_iter()
                .filter_map(|(hung, how)| {
                    let h = hung?;
                    let broke = h
                        .breaks
                        .map_or(String::new(), |b| format!(", broke at {b} kg"));
                    Some(format!("{how}, {} mm under {} kg{broke}", h.sag, h.kg))
                })
                .collect::<Vec<_>>()
                .join("; "),
            self.source
        );
        own.check()?;
        Ok(own)
    }
}

impl Material {
    /// This plastic with the `curl` your printer gives it, from the bar that was printed lying down: how far its ends
    /// rise off a flat table, in mm, before anything is hung on it.
    pub fn curled(&self, rises: f64) -> Result<Material, Error> {
        // A sheet that shrinks more the higher up, evenly, bends into a part of a ball.
        let curl = 8.0 * rises / LYING.iter().map(|l| l * l).sum::<f64>();
        if !(rises >= 0.0 && curl < 0.005) {
            return Err(Error::new(
                "the bar's ends rise by some tenths of a millimetre, up to a few: is that in mm?",
            ));
        }
        let measured = " (measured)";
        Ok(Material {
            name: format!("{}{measured}", self.name.trim_end_matches(measured)),
            curl: Some(curl),
            source: format!(
                "curling: a bar whose ends rose {rises} mm; the rest: {}",
                self.source
            ),
            ..self.clone()
        })
    }
}

impl Hung {
    /// The stiffness, and the strain it takes once if it was broken.
    fn read(&self, usual: f64) -> Result<(f64, Option<f64>), Error> {
        let [reach, wide, thick] = BAR;
        let strip = |young: f64| Strip::new(reach, [wide; 2], [thick; 2], young);
        if ![self.kg, self.sag, self.breaks.unwrap_or(1.0)]
            .iter()
            .all(|v| v.is_finite() && *v > 0.0)
        {
            return Err(Error::new("weights and movements must be more than 0"));
        }
        if self.breaks.is_some_and(|b| b < self.kg) {
            return Err(Error::new(
                "a bar can't break under less than it was seen to hold",
            ));
        }
        let (unit, _) = strip(1.0)
            .moved(self.sag)
            .ok_or_else(|| Error::new("the bar can't sag nearly as far as it is long"))?;
        let young = self.kg * WEIGHT / unit;
        if !(0.2..5.0).contains(&(young / usual)) {
            return Err(Error::new(format!(
                "{} mm under {} kg would make it {:.0} MPa stiff, where about {usual:.0} is usual: is the weight in \
                 kilograms, and the bar solid?",
                self.sag, self.kg, young
            )));
        }
        let once = self
            .breaks
            .map(|b| strip(young).under(b * WEIGHT).strain / BENT);
        Ok((young, once))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Bars of a known plastic, bent by the formula, give that plastic back.
    #[test]
    fn the_bars_give_back_the_plastic_they_are_made_of() {
        let pla = Material::named("pla").unwrap();
        let hang = |young: f64, once: f64| {
            let strip = Strip::new(BAR[0], [BAR[1]; 2], [BAR[2]; 2], young);
            // The weight that stretches it so far: halved in on, for the strain grows with it.
            let (mut low, mut high) = (0.0, 20.0);
            for _ in 0..60 {
                let middle = (low + high) / 2.0;
                match strip.under(middle * WEIGHT).strain < once * BENT {
                    true => low = middle,
                    false => high = middle,
                }
            }
            let breaks = low;
            Hung {
                kg: 0.5,
                sag: strip.under(0.5 * WEIGHT).sideways,
                breaks: Some(breaks),
            }
        };
        let got = pla
            .measured(Some(hang(3100.0, 0.012)), Some(hang(1900.0, 0.007)))
            .unwrap();
        for (got, want) in [
            (got.young.along, 3100.0),
            (got.young.across, 1900.0),
            (got.strain_once.along, 0.012),
            (got.strain_once.across, 0.007),
            (got.strain_often.along, 0.012 * 0.6),
        ] {
            assert!((got / want - 1.0).abs() < 1e-3, "{got} and {want}");
        }
        // Grams for kilograms, say.
        let wrong = Hung {
            kg: 500.0,
            sag: 5.0,
            breaks: None,
        };
        assert!(pla.measured(Some(wrong), None).is_err());
    }

    #[test]
    fn the_bars_are_sound() {
        let report = meshworks::Mesh::read(&bars().stl())
            .unwrap()
            .check(&meshworks::Options::default())
            .unwrap();
        assert!(report.mesh.watertight, "{:?}", report.findings);
        let size = bars().size();
        assert!(
            (size[2] - 118.0).abs() < 1e-9 && size[0] == 118.0,
            "{size:?}"
        );
    }
}
