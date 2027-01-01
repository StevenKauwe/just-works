//! Numbers with units, as a person writes them: `"80 °C"`, `"2.5 bar"`, `"100 kmol/h"`. A bare number is SI.

use crate::{Error, Result};
use serde::{Deserialize, Deserializer, Serialize};

macro_rules! quantities {
    ($($(#[$doc:meta])* $name:ident, $what:literal, [$($unit:literal = $scale:expr $(, + $shift:expr)?);* $(;)?];)*) => {$(
        $(#[$doc])*
        #[derive(Debug, Clone, Copy, PartialEq, PartialOrd, Serialize)]
        #[serde(transparent)]
        pub struct $name(pub f64);

        impl $name {
            /// Read a number and its unit; a bare number is SI.
            pub fn parse(text: &str) -> Result<Self> {
                let units: &[(&str, f64, f64)] = &[$(($unit, $scale, 0.0 $(+ $shift)?)),*];
                parse(text, $what, units).map($name)
            }
        }

        impl<'de> Deserialize<'de> for $name {
            fn deserialize<D: Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
                match Written::deserialize(d)? {
                    Written::Number(x) => Ok($name(x)),
                    Written::Text(text) => $name::parse(&text).map_err(serde::de::Error::custom),
                }
            }
        }
    )*};
}

#[derive(Deserialize)]
#[serde(untagged, expecting = "a number (SI) or text such as \"80 C\"")]
enum Written {
    Number(f64),
    Text(String),
}

const LB: f64 = 0.453_592_37;
const FT: f64 = 0.3048;
const PSI: f64 = 6_894.757_293_168;
const BTU: f64 = 1_055.055_852_62;
const F: f64 = 5.0 / 9.0;

quantities! {
    /// K
    Temperature, "temperature", ["K" = 1.0; "C" = 1.0, + 273.15; "°C" = 1.0, + 273.15; "degC" = 1.0, + 273.15; "F" = F, + 459.67 * F; "°F" = F, + 459.67 * F; "R" = F];
    /// K, as a difference
    TemperatureStep, "temperature difference", ["K" = 1.0; "C" = 1.0; "°C" = 1.0; "F" = F; "°F" = F; "R" = F];
    /// Pa, absolute
    Pressure, "pressure", ["Pa" = 1.0; "kPa" = 1e3; "MPa" = 1e6; "bar" = 1e5; "mbar" = 100.0; "atm" = 101_325.0; "psi" = PSI; "psia" = PSI; "mmHg" = 133.322_387_415; "torr" = 101_325.0 / 760.0];
    /// mol/s
    MolarFlow, "molar flow", ["mol/s" = 1.0; "mol/h" = 1.0 / 3600.0; "kmol/s" = 1e3; "kmol/h" = 1.0 / 3.6; "lbmol/h" = LB * 1e3 / 3600.0];
    /// kg/s
    MassFlow, "mass flow", ["kg/s" = 1.0; "g/s" = 1e-3; "kg/h" = 1.0 / 3600.0; "t/h" = 1.0 / 3.6; "t/d" = 1.0 / 86.4; "lb/h" = LB / 3600.0];
    /// W
    Power, "power", ["W" = 1.0; "kW" = 1e3; "MW" = 1e6; "kJ/h" = 1.0 / 3.6; "hp" = 745.699_871_582_27; "BTU/h" = BTU / 3600.0; "MMBTU/h" = BTU * 1e6 / 3600.0];
    /// m
    Length, "length", ["m" = 1.0; "cm" = 1e-2; "mm" = 1e-3; "km" = 1e3; "in" = FT / 12.0; "ft" = FT];
    /// m²
    Area, "area", ["m2" = 1.0; "m²" = 1.0; "cm2" = 1e-4; "ft2" = FT * FT];
    /// m³
    Volume, "volume", ["m3" = 1.0; "m³" = 1.0; "L" = 1e-3; "l" = 1e-3; "ft3" = FT * FT * FT; "gal" = 3.785_411_784e-3; "bbl" = 0.158_987_294_928];
    /// kg
    Mass, "mass", ["kg" = 1.0; "g" = 1e-3; "t" = 1e3; "lb" = LB];
    /// kg/mol
    MolarMass, "molar mass", ["kg/mol" = 1.0; "g/mol" = 1e-3; "kg/kmol" = 1e-3; "lb/lbmol" = 1e-3];
    /// s
    Time, "time", ["s" = 1.0; "ms" = 1e-3; "min" = 60.0; "h" = 3600.0; "d" = 86_400.0];
    /// W/(m² K)
    HeatTransfer, "heat transfer coefficient", ["W/m2/K" = 1.0; "W/(m2 K)" = 1.0; "kW/m2/K" = 1e3; "BTU/h/ft2/F" = BTU / 3600.0 / (FT * FT * F)];
    /// W/K
    Conductance, "heat conductance (UA)", ["W/K" = 1.0; "kW/K" = 1e3; "BTU/h/F" = BTU / 3600.0 / F];
    /// J/mol
    MolarEnergy, "molar energy", ["J/mol" = 1.0; "kJ/mol" = 1e3; "kJ/kmol" = 1.0; "cal/mol" = 4.184; "kcal/mol" = 4184.0; "BTU/lbmol" = BTU / (LB * 1e3)];
}

/// The number `text` starts with and what is written after it, without the space around them.
pub(crate) fn split(text: &str) -> Option<(f64, &str)> {
    let text = text.trim();
    let signed = |from: usize| from + usize::from(text[from..].starts_with(['+', '-']));
    let digits = |from: usize| from + text[from..].bytes().take_while(u8::is_ascii_digit).count();
    let mut end = digits(signed(0));
    if text[end..].starts_with('.') {
        end = digits(end + 1);
    }
    if text[end..].starts_with(['e', 'E']) {
        // Without digits after it, it belongs to the unit.
        let from = signed(end + 1);
        let last = digits(from);
        if last > from {
            end = last;
        }
    }
    let number: f64 = text[..end].parse().ok()?;
    number.is_finite().then(|| (number, text[end..].trim()))
}

fn parse(text: &str, what: &str, units: &[(&str, f64, f64)]) -> Result<f64> {
    let (number, unit) =
        split(text).ok_or_else(|| Error::input(format!("\"{text}\" is not a {what}")))?;
    if unit.is_empty() {
        return Ok(number);
    }
    if what == "pressure" && ["barg", "psig", "kPag", "bar(g)", "bar g"].contains(&unit) {
        return Err(Error::input(format!(
            "\"{text}\" is a gauge pressure; pressures here are absolute: add the atmosphere's, 1.01325 bar or 14.696 psi"
        )));
    }
    let spaced = |a: &str| a.split_whitespace().collect::<Vec<_>>().join(" ");
    units
        .iter()
        .find(|(name, ..)| *name == spaced(unit))
        .map(|(_, scale, shift)| (number * scale + shift, shift))
        .ok_or_else(|| {
            let known: Vec<&str> = units.iter().map(|u| u.0).collect();
            Error::input(format!(
                "\"{unit}\" is not a unit of {what} here; use one of {}",
                known.join(", ")
            ))
        })
        .and_then(|(x, shift)| {
            if *shift != 0.0 && x < 0.0 {
                return Err(Error::input(format!("\"{text}\" is below absolute zero")));
            }
            Ok(x)
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_what_people_write() {
        let near = |a: f64, b: f64| assert!((a - b).abs() < 1e-9 * b.abs(), "{a} {b}");
        near(Temperature::parse("80 °C").unwrap().0, 353.15);
        near(Temperature::parse("-40F").unwrap().0, 233.15);
        near(Temperature::parse("-40 C").unwrap().0, 233.15);
        near(Pressure::parse("1.5e2 kPa").unwrap().0, 150_000.0);
        near(Pressure::parse("14.695948775513 psi").unwrap().0, 101_325.0);
        near(MolarFlow::parse("3.6 kmol/h").unwrap().0, 1.0);
        near(Temperature::parse("300").unwrap().0, 300.0);
        let p: Pressure = serde_json::from_str("\"2 bar\"").unwrap();
        near(p.0, 2e5);
        assert!(
            Pressure::parse("2 K")
                .unwrap_err()
                .to_string()
                .contains("atm")
        );
        let said = |r: Result<f64>| r.unwrap_err().to_string();
        assert!(said(Pressure::parse("2 barg").map(|p| p.0)).contains("absolute"));
        assert!(said(Temperature::parse("-400 C").map(|t| t.0)).contains("\"-400 C\" is below"));
        assert!(Pressure::parse("bar").is_err());
        assert!(Pressure::parse("inf bar").is_err());
        assert!(Pressure::parse("1e999 bar").is_err());
        near(Pressure::parse(".5e1bar").unwrap().0, 5e5);
        assert_eq!(split("+2.e-1 e"), Some((0.2, "e")));
        assert_eq!(split("3 e5"), Some((3.0, "e5")));
        // Trying every length of this would take hours.
        assert!(Temperature::parse(&"3".repeat(1_000_000)).is_err());
    }
}
