//! Conflict-driven search over Boolean literals and integer bound literals.
//! A propagator explains a bound with the current bounds in its scope. Only
//! conflicts allocate permanent clauses. Explanations are intentionally
//! coarse, so a new propagator does not need a custom reason minimizer.
use crate::{lp::Row, *};
use std::{
    collections::{BTreeSet, HashSet},
    rc::Rc,
};

#[derive(Clone, Copy, Debug)]
pub(crate) struct Fact {
    var: Var,
    upper: bool,
    value: i64,
}
impl Fact {
    pub fn split(var: Var, d: Domain, high: bool) -> Self {
        let middle = d.lo as i128 + (d.hi as i128 - d.lo as i128) / 2;
        Self {
            var,
            upper: !high,
            value: (middle + i128::from(high)) as i64,
        }
    }
    fn opposite(self) -> Self {
        // Recorded facts always strictly tightened a nonempty interval.
        Self {
            upper: !self.upper,
            value: if self.upper {
                self.value + 1
            } else {
                self.value - 1
            },
            ..self
        }
    }
    fn holds(self, d: Domain) -> bool {
        if self.upper {
            d.hi <= self.value
        } else {
            d.lo >= self.value
        }
    }
    fn impossible(self, d: Domain) -> bool {
        if self.upper {
            d.lo > self.value
        } else {
            d.hi < self.value
        }
    }
}

type Reason = Rc<[usize]>;
pub(crate) type Propagation = Result<(), Reason>;
struct Entry {
    fact: Fact,
    old: i64,
    previous: Option<usize>,
    level: usize,
    reason: Reason,
}
pub(crate) struct State {
    pub vars: Vec<Domain>,
    trail: Vec<Entry>,
    last: Vec<[Option<usize>; 2]>,
    level: usize,
    // Each clause forbids the conjunction of its stored facts.
    clauses: Vec<Vec<Fact>>,
}
impl State {
    pub fn new(vars: &[Domain]) -> Self {
        Self {
            vars: vars.to_vec(),
            trail: vec![],
            last: vec![[None; 2]; vars.len()],
            level: 0,
            clauses: vec![],
        }
    }
    pub fn size(&self) -> usize {
        self.trail.len()
    }
    fn reason(&self, vs: impl IntoIterator<Item = Var>) -> Reason {
        vs.into_iter()
            .flat_map(|v| self.last[v].into_iter().flatten())
            .filter(|&i| self.trail[i].level > 0)
            .collect()
    }
    pub fn all(&self) -> Reason {
        self.reason(0..self.vars.len())
    }
    fn apply(&mut self, f: Fact, reason: &Reason) {
        let d = &mut self.vars[f.var];
        if f.holds(*d) {
            return;
        }
        debug_assert!(!f.impossible(*d));
        let end = if f.upper { &mut d.hi } else { &mut d.lo };
        let old = std::mem::replace(end, f.value);
        let previous = self.last[f.var][f.upper as usize].replace(self.trail.len());
        self.trail.push(Entry {
            fact: f,
            old,
            previous,
            level: self.level,
            reason: reason.clone(),
        });
    }
    pub fn decide(&mut self, f: Fact) {
        self.level += 1;
        self.apply(f, &Rc::default());
    }
    pub fn level(&self) -> usize {
        self.level
    }
    /// Fix one value using ordinary, independently backtrackable bound decisions.
    pub fn decide_value(&mut self, var: Var, value: i64) {
        let d = self.vars[var];
        debug_assert!((d.lo..=d.hi).contains(&value));
        if d.lo < value {
            self.decide(Fact {
                var,
                upper: false,
                value,
            });
        }
        if value < d.hi {
            self.decide(Fact {
                var,
                upper: true,
                value,
            });
        }
    }
    pub fn narrow(&mut self, var: Var, lo: i128, hi: i128, why: &Reason) -> Propagation {
        let d = self.vars[var];
        if lo > hi || lo > d.hi as i128 || hi < (d.lo as i128) {
            let mut conflict = why.to_vec();
            conflict.extend(self.last[var].iter().flatten());
            return Err(conflict.into());
        }
        if lo > d.lo as i128 {
            self.apply(
                Fact {
                    var,
                    upper: false,
                    value: lo as i64,
                },
                why,
            )
        }
        if hi < (d.hi as i128) {
            self.apply(
                Fact {
                    var,
                    upper: true,
                    value: hi as i64,
                },
                why,
            )
        }
        Ok(())
    }
    pub fn backtrack(&mut self, level: usize) {
        self.level = level;
        while self.trail.last().is_some_and(|e| e.level > level) {
            let e = self.trail.pop().unwrap();
            let f = e.fact;
            self.last[f.var][f.upper as usize] = e.previous;
            let d = &mut self.vars[f.var];
            if f.upper { d.hi = e.old } else { d.lo = e.old }
        }
    }
    /// Resolve implications in reverse trail order until one literal from
    /// the highest level remains (first UIP), then jump to the next level.
    pub fn learn(&mut self, why: Reason) -> bool {
        let mut cut: BTreeSet<_> = why
            .iter()
            .copied()
            .filter(|&i| self.trail[i].level > 0)
            .collect();
        while let Some(i) = cut.pop_last() {
            let e = &self.trail[i];
            let next = cut.last().map_or(0, |&k| self.trail[k].level);
            if next < e.level {
                let mut clause: Vec<_> = cut.iter().map(|&k| self.trail[k].fact).collect();
                let unit = e.fact.opposite();
                clause.push(e.fact);
                self.clauses.push(clause);
                self.backtrack(next);
                self.apply(unit, &cut.into_iter().collect());
                return true;
            }
            cut.extend(
                e.reason
                    .iter()
                    .copied()
                    .filter(|&j| self.trail[j].level > 0),
            );
        }
        false
    }
    pub fn units(&mut self) -> Propagation {
        'clause: for i in 0..self.clauses.len() {
            let mut unit = None;
            let mut why = vec![];
            for &f in &self.clauses[i] {
                let d = self.vars[f.var];
                if f.impossible(d) {
                    continue 'clause;
                }
                if f.holds(d) {
                    why.extend(self.last[f.var][f.upper as usize]);
                } else if unit.replace(f.opposite()).is_some() {
                    continue 'clause;
                }
            }
            if let Some(f) = unit {
                self.apply(f, &why.into())
            } else {
                return Err(why.into());
            }
        }
        Ok(())
    }
    pub fn linear(&mut self, row: &Row, guards: &[Lit]) -> Propagation {
        let (min, max) = row.range(&self.vars);
        if min >= row.lo && max <= row.hi {
            return Ok(());
        }
        let why = self.reason(
            row.terms
                .iter()
                .map(|t| t.0)
                .chain(guards.iter().map(|l| l.var)),
        );
        if min > row.hi || max < row.lo {
            return Err(why);
        }
        for &(v, c) in &row.terms {
            let d = self.vars[v];
            let a = d.lo as i128;
            let b = d.hi as i128;
            let (room_up, room_down) = if c > 0 {
                (row.hi - min, max - row.lo)
            } else {
                (max - row.lo, row.hi - min)
            };
            self.narrow(v, b - room_down / c.abs(), a + room_up / c.abs(), &why)?;
        }
        Ok(())
    }
    fn active(&self, l: Lit) -> bool {
        let d = self.vars[l.var];
        d.lo == d.hi && (d.lo == 1) == l.positive
    }
    pub fn propagate(&mut self, c: &Constraint, linear: Option<&Row>) -> Propagation {
        if !c.enforce.iter().all(|&l| self.active(l)) {
            return Ok(());
        }
        if let Some(r) = linear {
            return self.linear(r, &c.enforce);
        }
        let guards = c.enforce.iter().map(|l| l.var);
        match &c.kind {
            Kind::AllDifferent(vs) => {
                let why = self.reason(vs.iter().copied().chain(guards));
                let mut ids = HashSet::new();
                let mut taken = HashSet::new();
                for &v in vs {
                    let d = self.vars[v];
                    if !ids.insert(v) || d.lo == d.hi && !taken.insert(d.lo) {
                        return Err(why);
                    }
                }
                for &v in vs {
                    let d = self.vars[v];
                    if d.lo != d.hi {
                        self.narrow(
                            v,
                            d.lo as i128 + i128::from(taken.contains(&d.lo)),
                            d.hi as i128 - i128::from(taken.contains(&d.hi)),
                            &why,
                        )?;
                    }
                }
            }
            Kind::Element {
                index,
                values,
                target,
            } => {
                let why = self.reason([*index, *target].into_iter().chain(guards));
                let idx = self.vars[*index];
                let val = self.vars[*target];
                let mut support = vec![];
                for (k, &v) in values.iter().enumerate() {
                    if (idx.lo..=idx.hi).contains(&(k as i64)) && (val.lo..=val.hi).contains(&v) {
                        support.push((k as i64, v));
                    }
                }
                if support.is_empty() {
                    return Err(why);
                }
                self.narrow(
                    *index,
                    support[0].0 as i128,
                    support.last().unwrap().0 as i128,
                    &why,
                )?;
                self.narrow(
                    *target,
                    support.iter().map(|p| p.1 as i128).min().unwrap(),
                    support.iter().map(|p| p.1 as i128).max().unwrap(),
                    &why,
                )?;
            }
            Kind::Table { vars, allowed } => {
                let why = self.reason(vars.iter().copied().chain(guards));
                let mut mins = vec![i64::MAX; vars.len()];
                let mut maxs = vec![i64::MIN; vars.len()];
                let mut any = false;
                for tuple in allowed {
                    if vars.iter().zip(tuple).all(|(&v, &x)| {
                        let d = self.vars[v];
                        (d.lo..=d.hi).contains(&x)
                    }) {
                        any = true;
                        for (k, &x) in tuple.iter().enumerate() {
                            mins[k] = mins[k].min(x);
                            maxs[k] = maxs[k].max(x);
                        }
                    }
                }
                if !any {
                    return Err(why);
                }
                for (i, &v) in vars.iter().enumerate() {
                    self.narrow(v, mins[i] as i128, maxs[i] as i128, &why)?
                }
            }
            Kind::NoOverlap(xs) => {
                for (i, a) in xs.iter().enumerate() {
                    if a.size == 0 || a.presence.is_some_and(|l| !self.active(l)) {
                        continue;
                    }
                    for b in &xs[..i] {
                        if b.size == 0 || b.presence.is_some_and(|l| !self.active(l)) {
                            continue;
                        }
                        let why = self.reason(
                            [a.start, b.start]
                                .into_iter()
                                .chain(
                                    [a.presence, b.presence]
                                        .into_iter()
                                        .flatten()
                                        .map(|l| l.var),
                                )
                                .chain(guards.clone()),
                        );
                        let x = self.vars[a.start];
                        let y = self.vars[b.start];
                        let ab = x.lo as i128 + a.size as i128 <= y.hi as i128;
                        let ba = y.lo as i128 + b.size as i128 <= x.hi as i128;
                        match (ab, ba) {
                            (false, false) => return Err(why),
                            (true, true) => continue,
                            _ => {
                                let (l, r) = if ab { (a, b) } else { (b, a) };
                                let hi = self.vars[r.start].hi as i128 - l.size as i128;
                                let lo = self.vars[l.start].lo as i128 + l.size as i128;
                                self.narrow(l.start, i128::MIN, hi, &why)?;
                                self.narrow(r.start, lo, i128::MAX, &why)?;
                            }
                        }
                    }
                }
            }
            _ => unreachable!("linear constraint was not compiled"),
        }
        Ok(())
    }
}
