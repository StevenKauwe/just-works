use std::fmt;

pub type Result<T> = std::result::Result<T, Error>;

/// Why an answer could not be given. Nothing in this crate returns a number it knows to be wrong: a calculation that
/// did not converge is an error, never a result with a flag.
#[derive(Debug, Clone, PartialEq)]
pub enum Error {
    /// The request itself is wrong: the message says what and where.
    Input(String),
    /// No compound goes by this name, formula or CAS number; and the names nearest to it.
    UnknownCompound { name: String, close: Vec<String> },
    /// The model needs a property that this compound has no data for.
    Missing {
        compound: String,
        what: &'static str,
    },
    /// A state outside what the model describes.
    OutOfRange(String),
    /// A calculation that did not converge, and how far it was from it.
    NoConvergence { what: String, residual: f64 },
    /// A unit operation failed: which one, and why.
    Unit { unit: String, source: Box<Error> },
}

impl Error {
    pub fn input(message: impl Into<String>) -> Self {
        Error::Input(message.into())
    }

    /// What is wrong with a file or its settings, in the words of whoever writes them: serde names the types that the
    /// program reads them into.
    pub(crate) fn unread(error: &serde_json::Error) -> Self {
        let message = error.to_string();
        // Where it is wrong comes last, and only for a whole file.
        let place = message.rfind(" at line ").unwrap_or(message.len());
        let (what, place) = message.split_at(place);
        if what.starts_with("data did not match any variant") {
            return Error::Input(format!(
                "it is not written in any way that is known here{place}"
            ));
        }
        let Some((found, expected)) = what.rsplit_once(", expected ") else {
            return Error::Input(message);
        };
        let first = expected.split(' ').next().unwrap_or_default();
        let plain = match first {
            "f64" => "a number",
            "usize" | "u8" | "u32" | "u64" => "a whole number, zero or more",
            "struct" | "map" | "internally" | "adjacently" => "an object",
            "enum" | "variant" => "a name, or an object with one",
            "tuple" => "a list",
            _ => match expected {
                "a map" => "an object",
                "a sequence" => "a list",
                "a boolean" => "true or false",
                "a string" => "a text in quotes",
                _ => expected,
            },
        };
        let found = found
            .replace("invalid type: map", "invalid type: an object")
            .replace("invalid type: sequence", "invalid type: a list");
        Error::Input(format!("{found}, expected {plain}{place}"))
    }

    pub fn no_convergence(what: impl Into<String>, residual: f64) -> Self {
        Error::NoConvergence {
            what: what.into(),
            residual,
        }
    }

    /// This error, as the failure of the unit operation `unit`.
    pub fn in_unit(self, unit: &str) -> Self {
        Error::Unit {
            unit: unit.to_owned(),
            source: Box::new(self),
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Input(message) | Error::OutOfRange(message) => f.write_str(message),
            Error::UnknownCompound { name, close } => {
                write!(f, "no compound called \"{name}\"")?;
                if !close.is_empty() {
                    write!(f, "; close to it: {}", close.join(", "))?;
                }
                Ok(())
            }
            Error::Missing { compound, what } => write!(f, "{compound} has no data for its {what}"),
            // Some searches end with nothing to measure.
            Error::NoConvergence { what, residual } if residual.is_nan() => {
                write!(f, "{what} did not converge")
            }
            Error::NoConvergence { what, residual } => {
                write!(f, "{what} did not converge (residual {residual:.3e})")
            }
            Error::Unit { unit, source } => write!(f, "{unit}: {source}"),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Error::Unit { source, .. } => Some(source),
            _ => None,
        }
    }
}
