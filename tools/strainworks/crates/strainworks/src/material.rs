//! What a part is printed from.
use serde::{Deserialize, Serialize};

/// A printed plastic. A print is weaker between its layers than along them, so most figures come in two: `along` the
/// layers (X and Y) and `across` them (Z). Solid plastic: infill and few walls make a part softer and weaker.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Material {
    pub name: String,
    /// Stiffness (Young's modulus), in MPa.
    pub young: Pair,
    /// How much it narrows as it is stretched: 0.5 keeps its volume.
    pub poisson: f64,
    /// The strain it takes again and again and springs back from (0.01 is 1%).
    pub strain_often: Pair,
    /// The strain it takes once, as when a clip is pushed in for good.
    pub strain_once: Pair,
    /// The strain it breaks at when it is pulled slowly, having given long before. Without it nothing is said of where a
    /// part breaks, only of where it starts to give.
    #[serde(default)]
    pub strain_break: Option<Pair>,
    /// How much smaller it is once cooled (0.003 is 0.3%). It differs from spool to spool: measure it.
    pub shrink: Pair,
    /// How much more a layer shrinks than one a millimetre beneath it, near the bed: what makes a print curl. It is the
    /// printer's as much as the plastic's. Without it nothing is said of curling.
    #[serde(default)]
    pub curl: Option<f64>,
    /// Friction against the same plastic.
    pub friction: f64,
    /// Where the figures are from, and which are estimates.
    pub source: String,
}

/// A figure along the layers and across them.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Pair {
    pub along: f64,
    pub across: f64,
}

const fn pair(along: f64, across: f64) -> Pair {
    Pair { along, across }
}

/// A design guide's rule for clips: what is used often is given 60% of what is used once.
const OFTEN: f64 = 0.6;

impl Material {
    /// The names [`Material::named`] knows.
    pub const NAMES: [&str; 4] = ["pla", "petg", "abs", "tpu"];

    /// A plastic by name: `pla`, `petg`, `abs` or `tpu` (a hard one, 68D).
    pub fn named(name: &str) -> Option<Material> {
        // Strain once: strength over stiffness, both from the data sheet. The real curve bends over before it
        // breaks, so this is on the safe side.
        let made = |name: &str,
                    young: Pair,
                    poisson,
                    once: Pair,
                    last,
                    shrink,
                    curl,
                    friction,
                    source: &str| {
            Material {
                name: name.into(),
                young,
                poisson,
                strain_often: pair(once.along * OFTEN, once.across * OFTEN),
                strain_once: once,
                strain_break: last,
                shrink: pair(shrink, shrink),
                curl,
                friction,
                source: source.into(),
            }
        };
        Some(match name.to_ascii_lowercase().as_str() {
            "pla" => made(
                "PLA",
                pair(2680.0, 2160.0),
                0.35,
                pair(39.0 / 2680.0, 39.0 / 2680.0),
                Some(pair(0.122, 0.075)),
                0.003,
                Some(2.4e-4),
                0.45,
                "stiffness and strength: Bambu PLA Basic data sheet V2.0 (solid, annealed specimens); curling: \
                 plates of Budinoff and others 2020, on an open printer; shrinkage, friction and Poisson's ratio: \
                 estimates",
            ),
            "petg" => made(
                "PETG",
                pair(1810.0, 1540.0),
                0.38,
                pair(34.0 / 1810.0, 23.0 / 1540.0),
                Some(pair(0.086, 0.051)),
                0.004,
                Some(2.5e-4),
                0.45,
                "stiffness and strength: Bambu PETG HF data sheet V1.0 (solid specimens); curling, shrinkage, \
                 friction and Poisson's ratio: estimates",
            ),
            "abs" => made(
                "ABS",
                pair(1880.0, 1590.0),
                0.35,
                pair(41.0 / 1880.0, 32.0 / 1590.0),
                Some(pair(0.105, 0.047)),
                0.006,
                Some(2.8e-4),
                0.45,
                "stiffness (in bending) and strength: Bambu ABS data sheet V2.0 (solid, annealed specimens); curling: \
                 plates of Armillotta and others 2018, in a chamber at 75 °C, and more without one; shrinkage, \
                 friction and Poisson's ratio: estimates",
            ),
            "tpu" => made(
                "TPU",
                pair(1190.0, 600.0),
                0.45,
                pair(0.10, 0.05),
                None,
                0.008,
                None,
                0.6,
                "stiffness: Bambu TPU for AMS data sheet V1.0 (68D, solid specimens); everything else: estimates. \
                 Softer TPU (95A) is many times less stiff",
            ),
            _ => return None,
        })
    }

    /// Whether the figures make sense together.
    pub fn check(&self) -> Result<(), crate::Error> {
        let positive = [
            self.young.along,
            self.young.across,
            self.strain_often.along,
            self.strain_often.across,
            self.strain_once.along,
            self.strain_once.across,
        ];
        if !positive.iter().all(|v| v.is_finite() && *v > 0.0) {
            return Err(crate::Error::new(
                "a material's stiffness and strains must be more than 0",
            ));
        }
        if let Some(last) = self.strain_break
            && !(last.along >= self.strain_once.along && last.across >= self.strain_once.across)
        {
            return Err(crate::Error::new(
                "a material can't break at less strain than it takes once",
            ));
        }
        let ratio = self.young.along / self.young.across;
        if !(0.1..=10.0).contains(&ratio) {
            return Err(crate::Error::new(
                "a material may be at most ten times stiffer one way than the other",
            ));
        }
        // Beyond this a stretched block would give out more than was put in.
        let most = ratio * (1.0 - self.poisson) / 2.0 * 0.98;
        if !(0.0..=0.49).contains(&self.poisson) || self.poisson * self.poisson > most {
            return Err(crate::Error::new(format!(
                "Poisson's ratio {} is not between 0 and 0.49, or is too much for so uneven a material",
                self.poisson
            )));
        }
        if !(0.0..2.0).contains(&self.friction) {
            return Err(crate::Error::new("friction must be from 0 to 2"));
        }
        if ![self.shrink.along, self.shrink.across]
            .iter()
            .all(|s| (-0.2..0.2).contains(s))
        {
            return Err(crate::Error::new("shrinkage must be within 20%"));
        }
        if self.curl.is_some_and(|c| !(0.0..0.01).contains(&c)) {
            return Err(crate::Error::new(
                "a layer may shrink by at most 1% more for each millimetre: `curl` is from 0 to 0.01",
            ));
        }
        Ok(())
    }

    /// Stress (xx, yy, zz, xy, yz, zx) from strain (shears doubled), in MPa; the layers lie flat, along x and y.
    pub(crate) fn stiffness(&self) -> [[f64; 6]; 6] {
        let (e, ez, nu) = (self.young.along, self.young.across, self.poisson);
        let flex = [
            [1.0 / e, -nu / e, -nu / e],
            [-nu / e, 1.0 / e, -nu / e],
            [-nu / e, -nu / e, 1.0 / ez],
        ];
        let normal = crate::dense::inverse(flex.concat(), 3).expect("checked to be stable");
        let mut c = [[0.0; 6]; 6];
        for i in 0..3 {
            for j in 0..3 {
                c[i][j] = normal[i * 3 + j];
            }
        }
        c[3][3] = e / (2.0 * (1.0 + nu));
        c[4][4] = e.min(ez) / (2.0 * (1.0 + nu));
        c[5][5] = c[4][4];
        c
    }
}
