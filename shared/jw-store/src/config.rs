//! `config.toml`: how big the store may grow, when to warn, and how long a result lives by default.
use crate::Result;
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::time::Duration;

/// The store's settings. Sizes are written like `20GB`, `500MB` or `2GiB`; a time to live like `7d` or `12h`.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Config {
    /// Above this, unprotected results are collected after a save until the store is below it again.
    #[serde(default = "budget")]
    pub budget: String,
    /// Above this, every save warns.
    #[serde(default = "warn_at")]
    pub warn_at: String,
    /// How long a new result lives unless `--ttl` says otherwise; none: until collected for space.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ttl: Option<String>,
}

fn budget() -> String {
    "20GB".into()
}

fn warn_at() -> String {
    "15GB".into()
}

impl Default for Config {
    fn default() -> Config {
        Config {
            budget: budget(),
            warn_at: warn_at(),
            ttl: None,
        }
    }
}

impl Config {
    /// The file's settings, or the defaults where it has none.
    pub fn read(path: &Path) -> Result<Config> {
        let c: Config = match std::fs::read_to_string(path) {
            Ok(text) => toml::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))?,
            Err(_) => Config::default(),
        };
        c.check().map_err(|e| format!("{}: {e}", path.display()))?;
        Ok(c)
    }

    fn check(&self) -> Result<()> {
        self.budget()?;
        self.warn_at()?;
        self.ttl()?;
        Ok(())
    }

    pub fn budget(&self) -> Result<u64> {
        parse_size(&self.budget).map_err(|e| format!("budget: {e}"))
    }

    pub fn warn_at(&self) -> Result<u64> {
        parse_size(&self.warn_at).map_err(|e| format!("warn_at: {e}"))
    }

    pub fn ttl(&self) -> Result<Option<Duration>> {
        self.ttl
            .as_deref()
            .map(|t| humantime::parse_duration(t).map_err(|e| format!("ttl: {t:?}: {e}")))
            .transpose()
    }

    /// Change one setting; `ttl none` removes the default time to live.
    pub fn set(&mut self, key: &str, value: &str) -> Result<()> {
        match key {
            "budget" => self.budget = value.into(),
            "warn_at" => self.warn_at = value.into(),
            "ttl" => self.ttl = (value != "none").then(|| value.into()),
            _ => {
                return Err(format!(
                    "no setting {key:?}: the settings are budget, warn_at and ttl"
                ));
            }
        }
        self.check()
    }

    pub fn to_toml(&self) -> Result<String> {
        toml::to_string(self).map_err(|e| e.to_string())
    }
}

/// `20GB`, `1.5 GB`, `500MB`, `2GiB`, `4096` (bytes).
pub fn parse_size(s: &str) -> Result<u64> {
    let t = s.trim();
    let split = t
        .find(|c: char| !(c.is_ascii_digit() || c == '.'))
        .unwrap_or(t.len());
    let (num, unit) = t.split_at(split);
    let n: f64 = num
        .parse()
        .map_err(|_| format!("{s:?} is not a size like 20GB"))?;
    let scale: f64 = match unit.trim().to_ascii_lowercase().as_str() {
        "" | "b" => 1.0,
        "kb" | "k" => 1e3,
        "mb" | "m" => 1e6,
        "gb" | "g" => 1e9,
        "tb" | "t" => 1e12,
        "kib" => 1024.0,
        "mib" => 1024.0 * 1024.0,
        "gib" => 1024.0 * 1024.0 * 1024.0,
        "tib" => 1024.0 * 1024.0 * 1024.0 * 1024.0,
        _ => return Err(format!("{s:?} is not a size like 20GB")),
    };
    Ok((n * scale).round() as u64)
}
