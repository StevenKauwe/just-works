use std::collections::{BTreeMap, HashMap};

use crate::{
    Error,
    schema::{Color, Mixture, Named},
};
use brushworks_kit::spectral;

/// A colour's 8-bit sRGB (channels 0 to 1 in).
pub fn bytes(rgb: [f32; 3]) -> [u8; 3] {
    rgb.map(|v| (v * 255.).round() as u8)
}

pub(crate) fn hex(rgb: [f32; 3]) -> Color {
    let [r, g, b] = bytes(rgb);
    Named::Name(format!("#{r:02x}{g:02x}{b:02x}"))
}

pub(crate) fn srgb(rgb: [u8; 3]) -> [f32; 3] {
    rgb.map(|v| f32::from(v) / 255.)
}

fn linear(c: f32) -> f32 {
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

pub(crate) fn lab(rgb: [f32; 3]) -> [f32; 3] {
    let [r, g, b] = rgb.map(|c| linear(c.clamp(0., 1.)));
    let xyz = [
        (0.4124 * r + 0.3576 * g + 0.1805 * b) / 0.95047,
        0.2126 * r + 0.7152 * g + 0.0722 * b,
        (0.0193 * r + 0.1192 * g + 0.9505 * b) / 1.08883,
    ];
    let f = xyz.map(|t| {
        if t > 0.008856 {
            t.cbrt()
        } else {
            7.787 * t + 16. / 116.
        }
    });
    [
        116. * f[1] - 16.,
        500. * (f[0] - f[1]),
        200. * (f[1] - f[2]),
    ]
}

pub(crate) fn lightness(rgb: [f32; 3]) -> f32 {
    lab(rgb)[0]
}

pub(crate) struct Palette<'a> {
    entries: &'a BTreeMap<String, Color>,
    // The remaining depth matters: a shallow use must never hide an over-deep reference.
    resolved: HashMap<(&'a str, usize), [f32; 3]>,
}

impl<'a> Palette<'a> {
    pub fn new(entries: &'a BTreeMap<String, Color>) -> Self {
        Self {
            entries,
            resolved: HashMap::new(),
        }
    }

    pub fn validate(&mut self) -> Result<(), Error> {
        for name in self.entries.keys() {
            self.named(name, &format!("palette.{name}"), &mut Vec::new(), 0)?;
        }
        Ok(())
    }

    pub fn color(&mut self, color: &Color, path: &str) -> Result<[f32; 3], Error> {
        self.resolve(color, path, &mut Vec::new(), 0)
    }

    fn named(
        &mut self,
        name: &str,
        path: &str,
        chain: &mut Vec<&'a str>,
        depth: usize,
    ) -> Result<[f32; 3], Error> {
        let (name, entry) = self
            .entries
            .get_key_value(name)
            .ok_or_else(|| Error::at(path, format!("unknown palette name {name:?}")))?;
        if chain.contains(&name.as_str()) {
            return Err(Error::at(path, format!("palette cycle through {name:?}")));
        }
        if depth == 8 {
            return Err(Error::at(
                path,
                format!("palette depth exceeds 8 at {name:?}"),
            ));
        }
        let key = (name.as_str(), depth);
        if let Some(&color) = self.resolved.get(&key) {
            return Ok(color);
        }
        chain.push(name);
        let entry_path = format!("palette.{name}");
        let color = match entry {
            Named::Inline(m) => self.mixture(m, &entry_path, chain, depth + 1),
            _ => self.resolve(entry, &entry_path, chain, depth + 1),
        }?;
        chain.pop();
        self.resolved.insert(key, color);
        Ok(color)
    }

    fn resolve(
        &mut self,
        color: &Color,
        path: &str,
        chain: &mut Vec<&'a str>,
        depth: usize,
    ) -> Result<[f32; 3], Error> {
        match color {
            Named::Name(name) if name.starts_with('#') => {
                let digits = &name.as_bytes()[1..];
                if digits.len() != 6 || !digits.iter().all(u8::is_ascii_hexdigit) {
                    return Err(Error::at(path, "expected #rrggbb"));
                }
                let value = u32::from_str_radix(&name[1..], 16).expect("six hexadecimal digits");
                Ok(srgb([(value >> 16) as u8, (value >> 8) as u8, value as u8]))
            }
            Named::Name(name) => self.named(name, path, chain, depth),
            Named::Inline(_) if depth == 8 => Err(Error::at(path, "mixture depth exceeds 8")),
            Named::Inline(m) => self.mixture(m, path, chain, depth + 1),
        }
    }

    fn mixture(
        &mut self,
        mixture: &Mixture,
        path: &str,
        chain: &mut Vec<&'a str>,
        depth: usize,
    ) -> Result<[f32; 3], Error> {
        let path = format!("{path}.mix");
        let (scale, total) = weights(&mixture.mix, &path)?;
        if let [(only, _)] = &mixture.mix[..] {
            return self.resolve(only, &format!("{path}[0][0]"), chain, depth);
        }
        let mut bands = [0.; 38];
        for (i, (component, parts)) in mixture.mix.iter().enumerate() {
            let rgb = self.resolve(component, &format!("{path}[{i}][0]"), chain, depth)?;
            let fraction = (parts / scale) / total;
            for (sum, ks) in bands.iter_mut().zip(spectral::ks(rgb.map(f64::from))) {
                *sum += ks * fraction;
            }
        }
        Ok(srgb(bytes(spectral::colour(&bands).0.map(|v| v as f32))))
    }
}

// Scale before summing so even several of the largest finite weights can be normalized.
pub(crate) fn weights<T>(entries: &[(T, f64)], path: &str) -> Result<(f64, f64), Error> {
    if entries.is_empty() {
        return Err(Error::at(path, "expected at least one weighted colour"));
    }
    let mut scale = 0f64;
    for (i, &(_, weight)) in entries.iter().enumerate() {
        if !weight.is_finite() || weight <= 0. {
            return Err(Error::at(
                &format!("{path}[{i}][1]"),
                "weight must be positive and finite",
            ));
        }
        scale = scale.max(weight);
    }
    Ok((scale, entries.iter().map(|(_, w)| w / scale).sum()))
}
