//! `freeze` and `hydrate`: where the solids begin.

use crate::{Result, print, text};
use clap::{ArgGroup, Args};
use processworks::hydrates::{self, Brine};
use processworks::quantity::{Pressure, Temperature};
use processworks::{Flowsheet, Model, solids};
use serde_json::{Map, Value, json};

#[derive(Args)]
pub struct Mixture {
    /// What is in it, by mole fraction: "water=0.9,NaCl=rest".
    mixture: String,
    /// The fractions are of the mass.
    #[arg(long)]
    by_mass: bool,
    /// Print the result as JSON.
    #[arg(long)]
    json: bool,
}

#[derive(Args)]
pub struct Freeze {
    #[command(flatten)]
    mixture: Mixture,
    /// The property model; "pitzer" for water with a salt.
    #[arg(long, default_value = "pr")]
    model: String,
    /// Pressure, such as "1 atm"; a bare number is in pascal.
    #[arg(long, default_value = "1 atm")]
    p: String,
}

#[derive(Args)]
#[command(group(ArgGroup::new("at").required(true)))]
pub struct Hydrate {
    #[command(flatten)]
    mixture: Mixture,
    /// The property model: "cpa" where there is methanol or a glycol in it.
    #[arg(long, default_value = "srk")]
    model: String,
    /// Pressure, such as "70 bar", for the temperature below which hydrates form.
    #[arg(long, group = "at")]
    p: Option<String>,
    /// Temperature, such as "4 C", for the pressure above which they do.
    #[arg(long, group = "at", allow_hyphen_values = true)]
    t: Option<String>,
    /// A salt in the liquid water and its share of the brine's mass: "NaCl=0.035".
    #[arg(long)]
    salt: Option<String>,
}

/// A quantity as it is written: a bare number is in SI.
fn written(words: &str) -> Value {
    words
        .parse::<f64>()
        .map_or_else(|_| words.into(), Value::from)
}

impl Mixture {
    /// A flowsheet with the model, and the mole fractions.
    fn read(&self, model: &str) -> Result<(Flowsheet, Vec<f64>)> {
        let (mut names, mut shares, mut rest) = (Vec::new(), Vec::new(), None);
        for (i, part) in self.mixture.split(',').enumerate() {
            let (name, share) = part.split_once('=').unwrap_or((part, "rest"));
            names.push(name.trim());
            if share.trim() == "rest" {
                if rest.replace(i).is_some() {
                    return Err("only one compound can be the rest".into());
                }
                shares.push(0.0);
                continue;
            }
            let share: f64 = share
                .trim()
                .parse()
                .map_err(|_| format!("\"{share}\" is no share"))?;
            shares.push(share);
        }
        let sum: f64 = shares.iter().sum();
        if shares.iter().any(|s| !(0.0..=1.0).contains(s))
            || sum > 1.0 + 1e-9
            || (rest.is_none() && sum < 1.0 - 1e-6)
        {
            return Err("the shares must be from 0 to 1 and add up to 1".into());
        }
        if let Some(i) = rest {
            shares[i] = (1.0 - sum).max(0.0);
        }
        let first = Map::from_iter([(names[0].to_owned(), json!(1))]);
        let sheet = json!({
            "compounds": names, "model": model,
            "feeds": {"mixture": {"t": 300, "p": 1e5, "flow": 1, "composition": first}},
        });
        let sheet = Flowsheet::parse(&sheet.to_string()).map_err(text)?;
        if self.by_mass {
            let compounds = sheet.model().compounds();
            shares
                .iter_mut()
                .zip(compounds)
                .for_each(|(s, c)| *s /= c.molar_mass);
        }
        let sum: f64 = shares.iter().sum();
        shares.iter_mut().for_each(|s| *s /= sum);
        Ok((sheet, shares))
    }

    fn tell(&self, value: &Value, words: &str) -> Result<()> {
        print(&if self.json {
            format!("{value}\n")
        } else {
            format!("{words}\n")
        })
    }
}

impl Freeze {
    pub fn run(self) -> Result<()> {
        let (sheet, z) = self.mixture.read(&self.model)?;
        let model: &dyn Model = sheet.model();
        let p: Pressure = serde_json::from_value(written(&self.p)).map_err(text)?;
        let (known, unknown) = solids::known(model).map_err(text)?;
        let (t, which) = solids::freezing_point(model, p.0, &z, &known).map_err(text)?;
        let name = &known[which].name;
        let unknown: Vec<&str> = unknown
            .iter()
            .filter(|i| z[**i] > 0.0)
            .map(|i| model.compounds()[*i].name.as_str())
            .collect();
        let mut words = format!("{:.2} °C: {name} freezes out", t - 273.15);
        if !unknown.is_empty() {
            words += &format!(" (how {} melts is not known here)", unknown.join(", "));
        }
        let unchecked = solids::unchecked(model, &z, &known[which]);
        if !unchecked.is_empty() {
            words += &format!(
                "\nNot checked against measurements: {}",
                unchecked.join("; ")
            );
        }
        let value =
            json!({"t": t, "p": p.0, "solid": name, "unknown": unknown, "unchecked": unchecked});
        self.mixture.tell(&value, &words)
    }
}

impl Hydrate {
    pub fn run(self) -> Result<()> {
        let (sheet, z) = self.mixture.read(&self.model)?;
        let brine = match &self.salt {
            None => None,
            Some(salt) => {
                let (name, share) = salt.split_once('=').ok_or("give the salt as NaCl=0.035")?;
                let share = share
                    .trim()
                    .parse()
                    .map_err(|_| format!("\"{share}\" is no share"))?;
                Some(Brine::new(name.trim(), share).map_err(text)?)
            }
        };
        let found = match (&self.p, &self.t) {
            (Some(p), _) => {
                let p: Pressure = serde_json::from_value(written(p)).map_err(text)?;
                hydrates::temperature(sheet.model(), p.0, &z, brine)
            }
            (None, t) => {
                let t: Temperature =
                    serde_json::from_value(written(t.as_deref().unwrap_or_default()))
                        .map_err(text)?;
                hydrates::pressure(sheet.model(), t.0, &z, brine)
            }
        };
        let Some(f) = found.map_err(text)? else {
            return self
                .mixture
                .tell(&json!({"hydrates": false}), "no hydrates form there");
        };
        let value = json!({
            "hydrates": true, "t": f.t, "p": f.p, "structure": f.structure.name(), "water_per_gas": f.hydration,
            "unchecked": f.unchecked,
        });
        let mut words = format!(
            "hydrates form below {:.2} °C at {:.2} bar: structure {}, {:.2} molecules of water for each of gas",
            f.t - 273.15,
            f.p / 1e5,
            f.structure.name(),
            f.hydration
        );
        if !f.unchecked.is_empty() {
            words += &format!(
                "\nNot checked against measurements: {}",
                f.unchecked.join("; ")
            );
        }
        self.mixture.tell(&value, &words)
    }
}
