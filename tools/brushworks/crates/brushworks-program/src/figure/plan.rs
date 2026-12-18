use std::{borrow::Cow, collections::BTreeMap};

use super::{
    FaceReport, FigureReport,
    data::{Figure, Light},
};
use crate::{
    Error,
    color::{Palette, hex, lightness},
    schema::{Color, Mixture, Named},
};

/// Relative luminance (Y, 0 to 1) of CIE lightness L*.
pub fn luminance(l: f64) -> f64 {
    if l > 8. {
        ((l + 16.) / 116.).powi(3)
    } else {
        l / 903.3
    }
}
fn perceptual(y: f64) -> f64 {
    if y > 0.008856 {
        116. * y.cbrt() - 16.
    } else {
        903.3 * y
    }
}

impl Light {
    pub fn validate(&self, path: &str) -> Result<(), Error> {
        if self.key.as_ref().is_some_and(|key| key.len() < 2) {
            return Err(Error::at(
                &format!("{path}.key"),
                "expected at least two key colours",
            ));
        }
        if let Some(core) = self.core {
            if core.width <= 0. || core.width > 1. {
                return Err(Error::at(
                    &format!("{path}.core.width"),
                    "expected width in (0,1]",
                ));
            }
            if core.depth < 0. {
                return Err(Error::at(
                    &format!("{path}.core.depth"),
                    "depth must be nonnegative",
                ));
            }
        }
        if self.reflect < 0. {
            return Err(Error::at(
                &format!("{path}.reflect"),
                "reflect must be nonnegative",
            ));
        }
        if self.steps.is_some_and(|n| n < 2) {
            return Err(Error::at(
                &format!("{path}.steps"),
                "expected at least two steps",
            ));
        }
        Ok(())
    }

    fn value(&self, face: &FaceReport, lo: f64, hi: f64) -> f64 {
        let k = face.k;
        let intensity = k.max(0.) * (1. - face.occlusion);
        let mut l = match intensity {
            0. => lo,
            1. => hi,
            _ => perceptual(luminance(lo) + (luminance(hi) - luminance(lo)) * intensity),
        };
        if let Some(core) = self.core {
            l -= core.depth * (1. - k.abs() / core.width).max(0.);
        }
        if k < 0. {
            l += self.reflect * (-k).min(1.);
        }
        l = l.clamp(lo, hi);
        if let Some(n) = self.steps
            && hi > lo
        {
            let width = (hi - lo) / n as f64;
            let band = ((l - lo) / width).floor().min((n - 1) as f64);
            l = lo + (band + 0.5) * width;
        }
        l
    }
}

struct Swatch<'a> {
    authored: &'a Color,
    resolved: Color,
    l: f64,
}

fn mixture(a: &Color, b: &Color, parts: [f64; 2]) -> Color {
    Named::Inline(Mixture {
        mix: vec![(a.clone(), parts[0]), (b.clone(), parts[1])],
    })
}

fn suggest(
    key: &[Swatch<'_>],
    l: f64,
    palette: &mut Palette<'_>,
    path: &str,
) -> Result<Color, Error> {
    if l <= key[0].l {
        return Ok(key[0].authored.clone());
    }
    let high = &key[key.len() - 1];
    if l >= high.l {
        return Ok(high.authored.clone());
    }
    let i = key.partition_point(|s| s.l < l);
    let (a, b) = (&key[i - 1], &key[i]);
    let (mut lo, mut hi) = (0., 1.);
    for _ in 0..40 {
        let t = (lo + hi) * 0.5;
        let rgb = palette.color(&mixture(&a.resolved, &b.resolved, [1. - t, t]), path)?;
        if f64::from(lightness(rgb)) < l {
            lo = t;
        } else {
            hi = t;
        }
    }
    let parts = ((lo + hi) * 0.5 * 1000.).round() as u16;
    Ok(match parts {
        0 => a.authored.clone(),
        1000 => b.authored.clone(),
        _ => mixture(
            a.authored,
            b.authored,
            [f64::from(1000 - parts) / 1000., f64::from(parts) / 1000.],
        ),
    })
}

// Key colours resolve against the authored palette only, so one figure's plan never depends on another's.
pub(super) fn plan_keys(
    figures: &BTreeMap<String, Figure>,
    reports: &mut [FigureReport],
    palette: &mut Cow<'_, BTreeMap<String, Color>>,
) -> Result<(), Error> {
    let authored = palette.clone();
    let mut resolver = Palette::new(&authored);
    for report in reports.iter_mut() {
        let Some(light) = &figures[&report.name].light else {
            continue;
        };
        let Some(key) = &light.key else { continue };
        let path = format!("figures.{}.light.key", report.name);
        let mut swatches = Vec::with_capacity(key.len());
        for (j, color) in key.iter().enumerate() {
            let rgb = resolver.color(color, &format!("{path}[{j}]"))?;
            swatches.push(Swatch {
                authored: color,
                resolved: hex(rgb),
                l: f64::from(lightness(rgb)),
            });
        }
        swatches.sort_by(|a, b| a.l.total_cmp(&b.l));
        let (lo, hi) = (swatches[0].l, swatches[swatches.len() - 1].l);
        for face in &mut report.faces {
            let l = light.value(face, lo, hi);
            let color = suggest(&swatches, l, &mut resolver, &path)?;
            if palette.contains_key(&face.region) {
                return Err(Error::at(
                    &path,
                    format!(
                        "generated colour {:?} clashes with palette.{}",
                        face.region, face.region
                    ),
                ));
            }
            palette.to_mut().insert(face.region.clone(), color.clone());
            face.planned_l = Some(l);
            face.color = Some(color);
        }
    }
    Ok(())
}
