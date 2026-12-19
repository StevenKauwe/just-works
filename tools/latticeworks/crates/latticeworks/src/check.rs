//! Independent, direct evaluation on the public model. No search rows, cuts,
//! compiled literals, floating point, or solver state are used here.
use crate::{Expr, Kind, Lit, Model};
use std::collections::BTreeSet;

/// Check the entire assignment (including assumptions) and recompute every tier.
pub fn check(model: &Model, x: &[i64]) -> Result<Vec<i64>, String> {
    model.validate()?;
    validated(model, x)
}

// The solve entry point has already validated the model itself.
pub(crate) fn validated(model: &Model, x: &[i64]) -> Result<Vec<i64>, String> {
    if x.len() != model.vars.len() {
        return Err("assignment has wrong length".into());
    }
    for (i, (d, a)) in model.vars.iter().zip(x).enumerate() {
        if !(d.lo..=d.hi).contains(a) {
            return Err(format!("variable {i} out of range"));
        }
    }
    let holds = |l: &Lit| x[l.var] == i64::from(l.positive);
    let sum = |e: &Expr| {
        e.iter()
            .map(|&(v, c)| x[v] as i128 * c as i128)
            .sum::<i128>()
    };
    if !model.assumptions.iter().all(holds) {
        return Err("violated assumption".into());
    }
    for (i, c) in model.constraints.iter().enumerate() {
        if !c.enforce.iter().all(holds) {
            continue;
        }
        let ok = match &c.kind {
            Kind::Linear { terms, lo, hi } => (*lo as i128..=*hi as i128).contains(&sum(terms)),
            Kind::AtMostOne(vs) => vs.iter().filter(|&&v| x[v] != 0).count() <= 1,
            Kind::ExactlyOne(vs) => vs.iter().filter(|&&v| x[v] != 0).count() == 1,
            Kind::Implies(a, b) => !holds(a) || holds(b),
            Kind::Clause(ls) => ls.iter().any(holds),
            Kind::AllDifferent(vs) => {
                vs.iter().map(|&v| x[v]).collect::<BTreeSet<_>>().len() == vs.len()
            }
            Kind::Table { vars, allowed } => allowed
                .iter()
                .any(|row| vars.iter().map(|&v| x[v]).eq(row.iter().copied())),
            Kind::Element {
                index,
                values,
                target,
            } => usize::try_from(x[*index]).ok().and_then(|j| values.get(j)) == Some(&x[*target]),
            Kind::NoOverlap(items) => {
                let mut spans: Vec<_> = items
                    .iter()
                    .filter(|s| s.size > 0 && s.presence.as_ref().is_none_or(holds))
                    .map(|s| {
                        let t = x[s.start] as i128;
                        (t, t + s.size as i128)
                    })
                    .collect();
                spans.sort_unstable();
                spans.windows(2).all(|w| w[0].1 <= w[1].0)
            }
        };
        if !ok {
            return Err(format!(
                "constraint {i} failed ({})",
                c.name.as_deref().unwrap_or("unnamed")
            ));
        }
    }
    Ok(model.minimize.iter().map(|e| sum(e) as i64).collect())
}
