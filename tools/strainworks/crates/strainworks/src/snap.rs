//! Clips: an arm with a hook on its end, that bends aside as it is pushed in and springs back behind an edge.
use crate::bend::Verdict;
use crate::strip::Strip;
use crate::{Error, Material};
use serde::{Deserialize, Serialize};

/// A clip's arm, in millimetres and degrees.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Clip {
    /// From where the arm is held to the hook.
    pub length: f64,
    /// The arm's thickness, the way it bends, where it is held; and at the hook, if it thins.
    pub thickness: f64,
    #[serde(default)]
    pub thickness_at_hook: Option<f64>,
    pub width: f64,
    #[serde(default)]
    pub width_at_hook: Option<f64>,
    /// How far the hook reaches over the edge: how far the arm has to bend aside.
    pub catch: f64,
    /// The slope of the hook's front, from the way it is pushed: 30 is gentle, 90 is a wall.
    #[serde(default = "gentle")]
    pub lead: f64,
    /// The slope of its back, from the way it is pulled out: 90 holds for good.
    #[serde(default = "square")]
    pub back: f64,
    /// How many arms the part has.
    #[serde(default = "one")]
    pub arms: u32,
    /// How it is printed.
    #[serde(default)]
    pub printed: Printed,
    /// Friction, if not the material's own.
    #[serde(default)]
    pub friction: Option<f64>,
}

fn gentle() -> f64 {
    30.0
}
fn square() -> f64 {
    90.0
}
fn one() -> u32 {
    1
}

/// Which way the arm lies on the printer.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Printed {
    /// On its side or flat: the layers run along the arm, and it bends without pulling them apart.
    #[default]
    Lying,
    /// On end: bending pulls the layers apart.
    Standing,
}

/// How a clip does.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Snap {
    /// To bend one arm aside, in newtons.
    pub aside: f64,
    /// To push the part in, all arms together; `None` when it won't go in: the front is too steep for the friction.
    pub push_in: Option<f64>,
    /// To pull it out again; `None` when it holds until something breaks.
    pub pull_out: Option<f64>,
    /// The most the arm is stretched, and what it takes again and again, and once.
    pub strain: f64,
    pub often: f64,
    pub once: f64,
    pub verdict: Verdict,
    /// Changing only this one, the arm springs back time after time: no thicker than, no shorter than, a catch of no
    /// more than.
    pub thickest: f64,
    pub shortest: f64,
    pub most_catch: f64,
    pub notes: Vec<String>,
}

impl Clip {
    fn strip(&self, young: f64) -> Strip {
        Strip::new(
            self.length,
            [self.width, self.width_at_hook.unwrap_or(self.width)],
            [
                self.thickness,
                self.thickness_at_hook.unwrap_or(self.thickness),
            ],
            young,
        )
    }

    /// The force aside and the strain, if the arm reaches.
    fn bent(&self, young: f64) -> Option<(f64, f64)> {
        self.strip(young)
            .moved(self.catch)
            .map(|(force, curve)| (force, curve.strain))
    }

    /// How the clip does in a material.
    pub fn check(&self, material: &Material) -> Result<Snap, Error> {
        material.check()?;
        for (name, value) in [
            ("length", self.length),
            ("thickness", self.thickness),
            (
                "thickness at the hook",
                self.thickness_at_hook.unwrap_or(1.0),
            ),
            ("width", self.width),
            ("width at the hook", self.width_at_hook.unwrap_or(1.0)),
            ("catch", self.catch),
        ] {
            if !(value.is_finite() && value > 0.0 && value < 1e4) {
                return Err(Error::new(format!(
                    "the clip's {name} must be more than 0 mm"
                )));
            }
        }
        for (name, value) in [("front", self.lead), ("back", self.back)] {
            if !(1.0..=90.0).contains(&value) {
                return Err(Error::new(format!(
                    "the slope of the hook's {name} must be from 1 to 90 degrees"
                )));
            }
        }
        if self.arms == 0 {
            return Err(Error::new("a clip has at least one arm"));
        }
        let friction = self.friction.unwrap_or(material.friction);
        if !(0.0..2.0).contains(&friction) {
            return Err(Error::new("friction must be from 0 to 2"));
        }
        let of = |pair: crate::Pair| match self.printed {
            Printed::Lying => pair.along,
            Printed::Standing => pair.across,
        };
        let (young, often, once) = (
            of(material.young),
            of(material.strain_often),
            of(material.strain_once),
        );
        let (aside, strain) = self.bent(young).ok_or_else(|| {
            Error::new("the arm is too short to bend that far aside: it would have to fold over")
        })?;
        let slide = |degrees: f64| {
            let slope = degrees.to_radians().tan();
            let left = 1.0 - friction * slope;
            // Steeper than friction lets go of: pushing harder only presses harder.
            (degrees < 90.0 && left > 1e-9)
                .then(|| f64::from(self.arms) * aside * (friction + slope) / left)
        };
        // The largest or smallest value of one size that still springs back.
        let fits = |clip: Clip| clip.bent(young).is_some_and(|(_, strain)| strain <= often);
        let edge = |mut good: f64, mut bad: f64, with: &dyn Fn(f64) -> Clip| {
            for _ in 0..30 {
                let middle = 0.5 * (good + bad);
                if fits(with(middle)) {
                    good = middle
                } else {
                    bad = middle
                }
            }
            good
        };
        // Strain grows nearly in step with thickness and catch, and falls with the square of length: look well past.
        let room = often / strain;
        let thickest = edge(
            self.thickness * room * 0.2,
            self.thickness * room * 5.0,
            &|t| Clip {
                thickness: t,
                thickness_at_hook: self.thickness_at_hook.map(|h| h * t / self.thickness),
                ..self.clone()
            },
        );
        let shortest = {
            let long = self.length * room.recip().sqrt();
            edge((long * 5.0).max(self.catch * 5.0), long * 0.2, &|length| {
                Clip {
                    length,
                    ..self.clone()
                }
            })
        };
        let most_catch = edge(
            self.catch * room * 0.2,
            (self.catch * room * 5.0).min(self.length),
            &|catch| Clip {
                catch,
                ..self.clone()
            },
        );
        let mut notes = vec![
            "What the arm is fixed to is taken as stiff. If that gives, the clip is softer and strained less.".to_string(),
        ];
        if self.length < 5.0 * self.thickness {
            notes.push(
                "The arm is short for its thickness (under 5 times): it is somewhat softer than reckoned here, and a \
                 model of the part (`bend`) says more."
                    .into(),
            );
        }
        if self.printed == Printed::Standing {
            notes.push("Printed on end, the arm bends across its layers, where a print is weakest: print it lying if you can.".into());
        }
        notes.push("Round the corner where the arm begins, by half its thickness or more: a sharp one can double the strain there.".into());
        Ok(Snap {
            aside,
            push_in: slide(self.lead),
            pull_out: slide(self.back),
            strain,
            often,
            once,
            verdict: Verdict::of(strain / often, strain / once),
            thickest,
            shortest,
            most_catch,
            notes,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn clip() -> Clip {
        Clip {
            length: 20.0,
            thickness: 2.0,
            thickness_at_hook: None,
            width: 6.0,
            width_at_hook: None,
            catch: 1.0,
            lead: 30.0,
            back: 90.0,
            arms: 2,
            printed: Printed::Lying,
            friction: Some(0.3),
        }
    }

    /// Against the design guides' formulas: strain 1.5 t y / L², force aside 3 E I y / L³, and into its hole
    /// (friction + slope) / (1 - friction × slope) of that for each arm.
    #[test]
    fn a_clip_follows_the_design_guides() {
        let pla = Material::named("pla").unwrap();
        let snap = clip().check(&pla).unwrap();
        assert!((snap.strain / 0.0075 - 1.0).abs() < 0.01, "{}", snap.strain);
        let aside = 3.0 * 2680.0 * 6.0 * 8.0 / 12.0 / 8000.0;
        assert!((snap.aside / aside - 1.0).abs() < 0.01, "{}", snap.aside);
        let slope = 30f64.to_radians().tan();
        let push = 2.0 * snap.aside * (0.3 + slope) / (1.0 - 0.3 * slope);
        assert!((snap.push_in.unwrap() / push - 1.0).abs() < 1e-12);
        assert_eq!(snap.pull_out, None, "a square back holds");
        assert_eq!(snap.verdict, Verdict::SpringsBack);
    }

    #[test]
    fn what_it_advises_is_just_enough() {
        for name in Material::NAMES {
            let material = Material::named(name).unwrap();
            let bad = Clip {
                catch: 3.0,
                thickness_at_hook: Some(1.2),
                ..clip()
            };
            let snap = bad.check(&material).unwrap();
            for better in [
                Clip {
                    thickness: snap.thickest,
                    thickness_at_hook: Some(0.6 * snap.thickest),
                    ..bad.clone()
                },
                Clip {
                    length: snap.shortest,
                    ..bad.clone()
                },
                Clip {
                    catch: snap.most_catch,
                    ..bad.clone()
                },
            ] {
                let s = better.check(&material).unwrap();
                assert!(
                    (s.strain / s.often - 1.0).abs() < 0.01,
                    "{name} {better:?}: {}",
                    s.strain / s.often
                );
            }
        }
    }

    #[test]
    fn too_steep_a_front_never_goes_in() {
        let steep = Clip {
            lead: 75.0,
            ..clip()
        };
        assert_eq!(
            steep
                .check(&Material::named("pla").unwrap())
                .unwrap()
                .push_in,
            None
        );
        assert!(
            Clip {
                catch: 19.0,
                ..clip()
            }
            .check(&Material::named("tpu").unwrap())
            .is_err()
        );
    }
}
