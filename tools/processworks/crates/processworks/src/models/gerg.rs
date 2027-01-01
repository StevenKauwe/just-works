//! GERG-2008 for natural gas and its liquids: 21 components, the reference equation for metering and custody transfer
//! (O. Kunz and W. Wagner, J. Chem. Eng. Data 57 (2012) 3032; ISO 20765-2). It is explicit in the Helmholtz energy:
//!
//! `αʳ(δ, τ, x) = Σ xᵢ αʳₒᵢ(δ, τ) + Σᵢ<ⱼ xᵢ xⱼ Fᵢⱼ αʳᵢⱼ(δ, τ)`, with `δ = ρ/ρᵣ(x)` and `τ = Tᵣ(x)/T`.
//!
//! Densities, enthalpies and the rest are what the standard gives, with its own gas constant (8.314472), so they agree
//! with other implementations to the last digits.

mod data;

use super::helmholtz::Derivatives;
use super::{Model, Phase, Props, Want, molar_mass};
use crate::{Compound, Curve, Error, P_REF, R, Result, T_REF, compounds::Form};
use data::{COMPONENTS, Component, DEPARTURES, PAIRS};
use std::cell::RefCell;

/// The gas constant the equation was fitted with, and the older one of its ideal-gas heat capacities.
const R_GERG: f64 = 8.314472;
const R_STAR: f64 = 8.31451;

/// Where the standard's extended range ends: K and Pa.
const T_MIN: f64 = 60.0;
const T_MAX: f64 = 700.0;
const P_MAX: f64 = 70e6;
/// Below this temperature (K) the equation has no liquid water.
const T_WATER: f64 = 235.0;
const WATER: &str = "7732-18-5";

pub struct Gerg {
    compounds: Vec<Compound>,
    /// Two terms of heat capacity for each compound.
    cp: Vec<[Curve; 2]>,
    /// Critical volume (m³/mol) and temperature (K) of each compound.
    critical: Vec<[f64; 2]>,
    pairs: Vec<Pair>,
    shapes: Vec<Shape>,
    pure: Vec<Pure>,
    departures: Vec<Departure>,
}

/// Two compounds' share of the reducing functions, `y ab(a + b)/(β²a + b)` in their amounts `a` and `b`, for volume and
/// temperature.
struct Pair {
    a: usize,
    b: usize,
    y: [f64; 2],
    beta2: [f64; 2],
}

/// A reducing function over its own value: its derivatives by the moles of each compound, at one mole in all.
#[derive(Default)]
struct Reducing {
    value: f64,
    n: Vec<f64>,
    nn: Vec<f64>,
}

/// `α` and its derivatives by `δ` and `τ`, each times as many powers of them: `dt` is `δτ ∂²α/∂δ∂τ`.
#[derive(Default, Clone, Copy)]
struct Alpha {
    o: f64,
    d: f64,
    t: f64,
    dd: f64,
    dt: f64,
    tt: f64,
}

/// What multiplies the powers in a term.
#[derive(Clone, Copy, PartialEq)]
enum Shape {
    /// `exp(−δ^c)`, and 1 for `c = 0`.
    Decay(usize),
    /// `exp(q δ² + l δ)`
    Bell(f64, f64),
}

/// A term `δ^d τ^t` times one of the shapes.
struct Term {
    d: usize,
    t: f64,
    shape: usize,
}

/// An equation of pure compounds, with the compounds that have it and their factors for its terms.
struct Pure {
    terms: Vec<Term>,
    who: Vec<(usize, &'static [f64])>,
}

/// A departure function with its factors, and the pairs of compounds that have it with their `Fᵢⱼ`.
struct Departure {
    terms: Vec<Term>,
    n: Vec<f64>,
    who: Vec<(usize, usize, f64)>,
}

/// A term of the whole mixture at one temperature, as the density is looked for: `m δ^d` times a shape.
struct Warm {
    m: f64,
    d: usize,
    shape: usize,
}

#[derive(Default)]
struct Scratch {
    volume: Reducing,
    temperature: Reducing,
    /// `τ^t` of each term: the pure equations', then the departure functions'.
    tau: Vec<f64>,
    terms: Vec<Warm>,
    powers: Powers,
    /// By each compound's moles at constant `δ` and `τ`.
    n: Vec<Alpha>,
    /// `Fᵢⱼ αʳᵢⱼ`, row by row.
    cross: Vec<f64>,
    /// Its rows times the composition.
    with: Vec<f64>,
    derivatives: Derivatives,
}

thread_local! {
    static SCRATCH: RefCell<Scratch> = RefCell::default();
}

/// What one phase holds, beyond [`Props`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct State {
    /// mol/m³
    pub density: f64,
    /// J/mol and J/(mol K), from the crate's reference state.
    pub h: f64,
    pub s: f64,
    /// Heat capacities, J/(mol K).
    pub cv: f64,
    pub cp: f64,
    /// m/s
    pub speed_of_sound: f64,
}

/// `δ` to the powers terms have, and each shape `S` with `δ S'/S` and `δ` times the slope of that.
#[derive(Default)]
struct Powers {
    of: [f64; 8],
    shapes: Vec<[f64; 3]>,
}

impl Powers {
    fn at(&mut self, delta: f64, shapes: &[Shape]) {
        self.of[0] = 1.0;
        for i in 1..8 {
            self.of[i] = self.of[i - 1] * delta;
        }
        self.shapes.clear();
        for shape in shapes {
            self.shapes.push(match *shape {
                Shape::Decay(0) => [1.0, 0.0, 0.0],
                Shape::Decay(c) => {
                    let (power, c) = (self.of[c], c as f64);
                    [(-power).exp(), -c * power, -c * c * power]
                }
                Shape::Bell(q, l) => {
                    let (q, l) = (q * self.of[2], l * delta);
                    [(q + l).exp(), 2.0 * q + l, 4.0 * q + l]
                }
            });
        }
    }

    /// `δ^d` times a shape, and what its first and second derivatives (times `δ` and `δ²`) are multiples of it by.
    fn term(&self, d: usize, shape: usize) -> (f64, f64, f64) {
        let [value, slope, bend] = self.shapes[shape];
        let k = d as f64 + slope;
        (self.of[d] * value, k, k * (k - 1.0) + bend)
    }
}

impl Alpha {
    /// Add `e` with the multiples `k` and `kk` of its derivatives by `δ`, and its power `t` of `τ`.
    fn add(&mut self, e: f64, (k, kk): (f64, f64), t: f64) {
        self.o += e;
        self.d += e * k;
        self.t += e * t;
        self.dd += e * kk;
        self.dt += e * k * t;
        self.tt += e * t * (t - 1.0);
    }

    fn add_scaled(&mut self, by: f64, a: &Alpha) {
        self.o += by * a.o;
        self.d += by * a.d;
        self.t += by * a.t;
        self.dd += by * a.dd;
        self.dt += by * a.dt;
        self.tt += by * a.tt;
    }
}

impl Gerg {
    /// The equation for `compounds`, which it knows by their CAS numbers.
    pub fn new(compounds: Vec<Compound>) -> Result<Self> {
        if compounds.is_empty() {
            return Err(Error::input("a model needs at least one compound"));
        }
        let mut who = Vec::with_capacity(compounds.len());
        for c in &compounds {
            let known = COMPONENTS.iter().position(|g| g.cas == c.cas);
            who.push(known.ok_or_else(|| Error::Missing {
                compound: c.name.clone(),
                what: "GERG-2008 equation (it is not one of the 21 components)",
            })?);
        }
        let curve = |a: f64, [b, c, d, e]: [f64; 4]| {
            // A term that isn't there has no temperature either: any will do.
            let some = |t: f64| if t == 0.0 { 1.0 } else { t };
            let form = Form::AlyLee([a, R_STAR * b, some(c), R_STAR * d, some(e)]);
            Curve::new(form, 1.0, 1e4)
        };
        let cp = who.iter().map(|&g| {
            let [a, b, c, d, e, f, g, h, i] = COMPONENTS[g].cp;
            [
                curve(R_GERG + R_STAR * (a - 1.0), [b, c, d, e]),
                curve(0.0, [f, g, h, i]),
            ]
        });
        let mut pairs = Vec::new();
        for j in 0..who.len() {
            for i in 0..j {
                // The table is for the pair in the table's own order.
                let (a, b) = if who[i] <= who[j] { (i, j) } else { (j, i) };
                let (first, second) = (who[a], who[b]);
                let [bv, gv, bt, gt] = if first == second {
                    [1.0; 4]
                } else {
                    PAIRS[first * (41 - first) / 2 + second - first - 1]
                };
                let (one, other) = (&COMPONENTS[first], &COMPONENTS[second]);
                let v = (one.rho_c.cbrt().recip() + other.rho_c.cbrt().recip()).powi(3) / 8.0;
                pairs.push(Pair {
                    a,
                    b,
                    y: [
                        2.0 * bv * gv * v,
                        2.0 * bt * gt * (one.tc * other.tc).sqrt(),
                    ],
                    beta2: [bv * bv, bt * bt],
                });
            }
        }
        let mut shapes = Vec::new();
        let mut shape = |new: Shape| {
            shapes.iter().position(|s| *s == new).unwrap_or_else(|| {
                shapes.push(new);
                shapes.len() - 1
            })
        };
        let mut pure: Vec<Pure> = Vec::new();
        for (i, &g) in who.iter().enumerate() {
            let Component { terms, n, .. } = COMPONENTS[g];
            let same = |p: &&mut Pure| std::ptr::eq(COMPONENTS[who[p.who[0].0]].terms, terms);
            match pure.iter_mut().find(same) {
                Some(pure) => pure.who.push((i, n)),
                None => pure.push(Pure {
                    terms: terms
                        .iter()
                        .map(|term| Term {
                            d: term.d,
                            t: term.t,
                            shape: shape(Shape::Decay(term.c)),
                        })
                        .collect(),
                    who: vec![(i, n)],
                }),
            }
        }
        let mut departures = Vec::new();
        for (list, terms) in DEPARTURES {
            let have = |pair: &Pair| {
                let of = (who[pair.a], who[pair.b]);
                let found = list.iter().find(|(i, j, _)| (*i, *j) == of);
                found.map(|(_, _, f)| (pair.a, pair.b, *f))
            };
            let here: Vec<_> = pairs.iter().filter_map(have).collect();
            if here.is_empty() {
                continue;
            }
            let mut departure = Departure {
                terms: Vec::new(),
                n: Vec::new(),
                who: here,
            };
            for term in *terms {
                // −η(δ − ε)² − β(δ − γ) = q δ² + l δ + c
                let (q, l) = (-term.eta, 2.0 * term.eta * term.epsilon - term.beta);
                let c = term.beta * term.gamma - term.eta * term.epsilon * term.epsilon;
                departure.n.push(term.n * c.exp());
                departure.terms.push(Term {
                    d: term.d,
                    t: term.t,
                    shape: shape(if (q, l) == (0.0, 0.0) {
                        Shape::Decay(0)
                    } else {
                        Shape::Bell(q, l)
                    }),
                });
            }
            departures.push(departure);
        }
        Ok(Gerg {
            cp: cp.collect(),
            critical: who
                .iter()
                .map(|&g| [1.0 / COMPONENTS[g].rho_c, COMPONENTS[g].tc])
                .collect(),
            pairs,
            shapes,
            pure,
            departures,
            compounds,
        })
    }

    /// Density, heat capacities and speed of sound of one phase, whether or not it is stable.
    pub fn state(&self, t: f64, p: f64, x: &[f64], phase: Phase) -> Result<State> {
        SCRATCH.with_borrow_mut(|s| {
            let (delta, _) = self.solve(t, p, x, phase, s)?;
            let a = self.alpha(delta, x, s);
            let density = delta / s.volume.value;
            let z = p / (R_GERG * t * density);
            let (h, entropy) = self.ideal_gas(t, p, x)?;
            let cp_gas: f64 = self
                .cp
                .iter()
                .zip(x)
                .map(|([one, two], x)| x * (one.at(t) + two.at(t)))
                .sum();
            let cv = cp_gas / R_GERG - 1.0 - a.tt;
            let by_t = 1.0 + a.d - a.dt;
            let by_density = 1.0 + 2.0 * a.d + a.dd;
            let m = molar_mass(&self.compounds, x);
            let sound = R_GERG * t / m * (by_density + by_t * by_t / cv);
            if !(cv > 0.0 && by_density > 0.0 && sound > 0.0) {
                return Err(Error::OutOfRange(format!(
                    "GERG-2008 gives an impossible heat capacity at {t:.2} K and {p:.4e} Pa"
                )));
            }
            Ok(State {
                density,
                h: h + R_GERG * t * (a.t + z - 1.0),
                s: entropy + R_GERG * (a.t - a.o + z.ln()),
                cv: R_GERG * cv,
                cp: R_GERG * (cv + by_t * by_t / by_density),
                speed_of_sound: sound.sqrt(),
            })
        })
    }

    /// The reducing volume (`which` 0) or temperature (1), with second derivatives if `second`.
    fn reduce(&self, which: usize, x: &[f64], second: bool, out: &mut Reducing) {
        let n = x.len();
        out.n.clear();
        out.nn.clear();
        if second {
            out.nn.resize(n * n, 0.0);
        }
        // Y = Σ over pairs, of degree two in the moles.
        let mut y = 0.0;
        for (i, (&x, own)) in x.iter().zip(&self.critical).enumerate() {
            let own = own[which];
            y += x * x * own;
            out.n.push(2.0 * x * own);
            if second {
                out.nn[i * n + i] = 2.0 * own;
            }
        }
        for pair in &self.pairs {
            let (i, j, c, of) = (pair.a, pair.b, pair.beta2[which], pair.y[which]);
            let (mut a, mut b) = (x[i], x[j]);
            let there = a + b > 0.0;
            if !there {
                // The second derivatives depend only on the ratio of two amounts. With neither there, any will do.
                (a, b) = (1.0, 1.0);
            }
            let d = c * a + b;
            let f = a * b * (a + b) / d;
            let f_a = (b * (2.0 * a + b) - f * c) / d;
            let f_b = (a * (a + 2.0 * b) - f) / d;
            if there {
                y += of * f;
                out.n[i] += of * f_a;
                out.n[j] += of * f_b;
            }
            if second {
                out.nn[i * n + i] += of * 2.0 * (b - c * f_a) / d;
                out.nn[j * n + j] += of * 2.0 * (a - f_b) / d;
                let f_ab = of * (2.0 * (a + b) - f_a - c * f_b) / d;
                out.nn[i * n + j] += f_ab;
                out.nn[j * n + i] += f_ab;
            }
        }
        // The volume of n moles is Y/n, the temperature Y/n²; then everything over the value.
        let k = 1.0 + which as f64;
        if second {
            for i in 0..n {
                for j in 0..n {
                    let of = &mut out.nn[i * n + j];
                    *of = (*of - k * (out.n[i] + out.n[j]) + k * (k + 1.0) * y) / y;
                }
            }
        }
        out.n.iter_mut().for_each(|n| *n = *n / y - k);
        out.value = y;
    }

    /// The reduced density of `phase` at `t` and `p`, and which phase it really is. Leaves the reducing functions and
    /// the powers of `τ` in `s`.
    fn solve(
        &self,
        t: f64,
        p: f64,
        x: &[f64],
        phase: Phase,
        s: &mut Scratch,
    ) -> Result<(f64, Phase)> {
        debug_assert_eq!(x.len(), self.compounds.len());
        if !((T_MIN..=T_MAX).contains(&t) && p > 0.0 && p <= P_MAX) {
            return Err(Error::OutOfRange(format!(
                "GERG-2008 holds from {T_MIN} to {T_MAX} K and up to {P_MAX:.0e} Pa, not at {t:.2} K and {p:.4e} Pa"
            )));
        }
        self.reduce(0, x, false, &mut s.volume);
        self.reduce(1, x, false, &mut s.temperature);
        let tau = s.temperature.value / t;
        self.warm(tau.ln(), x, s);
        // p/(ρᵣ R T): what δ(1 + δ ∂α/∂δ) has to come to.
        let target = p * s.volume.value / (R_GERG * t);
        let (terms, powers) = (&s.terms, RefCell::new(&mut s.powers));
        // `δ(1 + δ ∂α/∂δ)` and its derivative by `δ`: the pressure and its slope over `ρᵣ R T`.
        let pressure = |delta: f64| {
            let mut powers = powers.borrow_mut();
            powers.at(delta, &self.shapes);
            let (mut d, mut dd) = (0.0, 0.0);
            for term in terms {
                let (e, k, kk) = powers.term(term.d, term.shape);
                d += term.m * e * k;
                dd += term.m * e * kk;
            }
            (delta * (1.0 + d), 1.0 + 2.0 * d + dd)
        };
        let look = |phase| match phase {
            Phase::Vapor => from_below(pressure, target, tau),
            Phase::Liquid => from_above(pressure, target, tau),
        };
        let other = match phase {
            Phase::Vapor => Phase::Liquid,
            Phase::Liquid => Phase::Vapor,
        };
        let looks = |delta: f64| {
            if delta < 1.0 {
                Phase::Vapor
            } else {
                Phase::Liquid
            }
        };
        let Some(delta) = look(phase).or_else(|| look(other)) else {
            return Err(Error::OutOfRange(format!(
                "GERG-2008 has no density at {t:.2} K and {p:.4e} Pa"
            )));
        };
        // Found where it was looked for, it is what was asked; if not, only a second root beside it tells them apart.
        let root = if looks(delta) == phase
            || look(other).is_some_and(|other| (other / delta - 1.0).abs() > 1e-9)
        {
            phase
        } else {
            looks(delta)
        };
        Ok((delta, root))
    }

    /// Everything that depends on temperature and composition but not on density.
    fn warm(&self, ln_tau: f64, x: &[f64], s: &mut Scratch) {
        s.tau.clear();
        s.terms.clear();
        let mut push = |term: &Term, n: f64| {
            let tau = (term.t * ln_tau).exp();
            s.tau.push(tau);
            s.terms.push(Warm {
                m: n * tau,
                d: term.d,
                shape: term.shape,
            });
        };
        for one in &self.pure {
            for (k, term) in one.terms.iter().enumerate() {
                push(term, one.who.iter().map(|(i, n)| x[*i] * n[k]).sum());
            }
        }
        for one in &self.departures {
            let amount: f64 = one.who.iter().map(|(i, j, f)| x[*i] * x[*j] * f).sum();
            for (term, n) in one.terms.iter().zip(&one.n) {
                push(term, amount * n);
            }
        }
    }

    /// `αʳ` of the mixture at `delta`, and by the moles of each compound in `s.n` and `s.cross`.
    fn alpha(&self, delta: f64, x: &[f64], s: &mut Scratch) -> Alpha {
        let n = x.len();
        s.powers.at(delta, &self.shapes);
        s.n.clear();
        s.n.resize(n, Alpha::default());
        s.cross.clear();
        s.cross.resize(n * n, 0.0);
        let mut taus = s.tau.iter();
        for Pure { terms, who } in &self.pure {
            for ((k, term), tau) in terms.iter().enumerate().zip(&mut taus) {
                let (e, by, by2) = s.powers.term(term.d, term.shape);
                for (i, n) in who {
                    s.n[*i].add(n[k] * tau * e, (by, by2), term.t);
                }
            }
        }
        let mut whole = Alpha::default();
        for (one, &x) in s.n.iter().zip(x) {
            whole.add_scaled(x, one);
        }
        let mut excess = Alpha::default();
        for one in &self.departures {
            let mut pair = Alpha::default();
            for ((term, n), tau) in one.terms.iter().zip(&one.n).zip(&mut taus) {
                let (e, by, by2) = s.powers.term(term.d, term.shape);
                pair.add(n * tau * e, (by, by2), term.t);
            }
            for &(i, j, f) in &one.who {
                excess.add_scaled(x[i] * x[j] * f, &pair);
                s.n[i].add_scaled(x[j] * f, &pair);
                s.n[j].add_scaled(x[i] * f, &pair);
                s.cross[i * n + j] = f * pair.o;
                s.cross[j * n + i] = f * pair.o;
            }
        }
        // The double sum is over the moles once: Σ nᵢ nⱼ Fᵢⱼ αᵢⱼ / n.
        for i in 0..n {
            s.n[i].add_scaled(-1.0, &excess);
        }
        whole.add_scaled(1.0, &excess);
        whole
    }

    #[allow(clippy::too_many_arguments)]
    fn fill(
        &self,
        t: f64,
        p: f64,
        x: &[f64],
        phase: Phase,
        want: Want,
        out: &mut Props,
        s: &mut Scratch,
    ) -> Result<()> {
        let n = x.len();
        let wet = |(c, x): (&Compound, &f64)| c.cas == WATER && *x > 0.0;
        if t < T_WATER && self.compounds.iter().zip(x).any(wet) {
            return Err(Error::OutOfRange(format!(
                "GERG-2008 has no liquid water below {T_WATER} K, so at {t:.2} K it can't tell whether any forms"
            )));
        }
        let (delta, root) = self.solve(t, p, x, phase, s)?;
        out.root = Some(root);
        let a = self.alpha(delta, x, s);
        if want == Want::Hessian {
            self.reduce(0, x, true, &mut s.volume);
            self.reduce(1, x, true, &mut s.temperature);
        }
        let v = s.volume.value / delta;
        out.volume = v;
        // δ goes with the reducing volume over V, τ with the reducing temperature over T: the chain rule.
        let (b, c) = (&s.volume, &s.temperature);
        let der = &mut s.derivatives;
        der.v = -a.d / v;
        der.vv = (a.dd + 2.0 * a.d) / (v * v);
        der.tv = a.dt / (v * t);
        der.n.clear();
        der.nv.clear();
        der.nt.clear();
        der.nn.clear();
        for i in 0..n {
            let (one, b, c) = (&s.n[i], b.n[i], c.n[i]);
            // `one` is at constant mole numbers of the others, one mole in all: α itself is in it.
            der.n.push(one.o + a.d * b + a.t * c);
            der.nv.push(-(one.d + (a.dd + a.d) * b + a.dt * c) / v);
            der.nt.push(-(one.t + a.dt * b + (a.tt + a.t) * c) / t);
        }
        if want == Want::Hessian {
            // By two compounds at constant δ and τ, less what the sums over all of them take away.
            let with = &mut s.with;
            with.clear();
            with.extend(
                s.cross
                    .chunks_exact(n)
                    .map(|row| row.iter().zip(x).map(|(f, x)| f * x).sum::<f64>()),
            );
            let excess = with.iter().zip(x).map(|(f, x)| f * x).sum::<f64>(); // twice the sum over pairs
            for i in 0..n {
                let ni = &s.n[i];
                for j in 0..n {
                    let nj = &s.n[j];
                    let fixed = s.cross[i * n + j] - with[i] - with[j] + excess;
                    der.nn.push(
                        fixed
                            + ni.d * b.n[j]
                            + nj.d * b.n[i]
                            + ni.t * c.n[j]
                            + nj.t * c.n[i]
                            + a.dd * b.n[i] * b.n[j]
                            + a.dt * (b.n[i] * c.n[j] + b.n[j] * c.n[i])
                            + a.tt * c.n[i] * c.n[j]
                            + a.d * b.nn[i * n + j]
                            + a.t * c.nn[i * n + j],
                    );
                }
            }
        }
        // With the crate's gas constant the same state is at a pressure this much lower; ln φ is the same.
        let scale = R / R_GERG;
        der.fill(t, p * scale, v, want, out);
        out.dp.iter_mut().for_each(|dp| *dp *= scale);
        Ok(())
    }
}

/// The least density at which the pressure rises through `target`. Below the vapour's turning point the pressure bends
/// down, so Newton's method from a thin gas climbs to the root without passing it. Below the critical temperature the
/// equation has deep false loops between vapour and liquid: short steps from a thin gas can't land in them.
fn from_below(pressure: impl Fn(f64) -> (f64, f64), target: f64, tau: f64) -> Option<f64> {
    let mut delta = if tau > 1.0 { target.min(0.1) } else { target };
    let (mut lo, mut hi) = (0.0, f64::INFINITY);
    for _ in 0..100 {
        let (p, slope) = pressure(delta);
        let miss = target - p;
        if miss > 0.0 {
            if slope <= 0.0 && hi == f64::INFINITY {
                return None;
            }
            lo = delta;
        } else {
            hi = delta;
        }
        let step = miss / slope;
        if step.abs() < 1e-8 * delta && slope > 0.0 {
            return Some(delta + step);
        }
        let mut next = delta + step;
        if slope <= 0.0 || next <= lo || next >= hi {
            next = 0.5 * (lo + hi);
        }
        next = next.min(1.3 * delta.max(0.1));
        delta = next;
    }
    None
}

/// The greatest density at which the pressure rises through `target`: down from a density above the liquid's.
fn from_above(pressure: impl Fn(f64) -> (f64, f64), target: f64, tau: f64) -> Option<f64> {
    // Guggenheim's saturated liquid, and some more.
    let cold = (1.0 - 1.0 / tau).max(0.0);
    let mut delta = 1.1 * (1.0 + 1.75 * cold.cbrt() + 0.75 * cold).max(2.0);
    let (mut lo, mut hi) = (0.0, f64::INFINITY);
    for _ in 0..100 {
        let (p, slope) = pressure(delta);
        let miss = target - p;
        if miss <= 0.0 {
            if slope <= 0.0 && lo == 0.0 {
                return None;
            }
            hi = delta;
        } else {
            lo = delta;
        }
        let step = miss / slope;
        if step.abs() < 1e-8 * delta && slope > 0.0 {
            return Some(delta + step);
        }
        let mut next = delta + step;
        if hi == f64::INFINITY && slope <= 0.0 {
            next = 1.2 * delta;
        } else if slope <= 0.0 || next <= lo || next >= hi {
            next = 0.5 * (lo + hi);
        }
        next = next.clamp(0.8 * delta, 1.2 * delta);
        delta = next;
    }
    None
}

impl Model for Gerg {
    fn name(&self) -> &str {
        "gerg2008"
    }

    fn compounds(&self) -> &[Compound] {
        &self.compounds
    }

    fn temperatures(&self, _p: f64) -> (f64, f64) {
        (T_MIN, T_MAX)
    }

    fn props(
        &self,
        t: f64,
        p: f64,
        x: &[f64],
        phase: Phase,
        want: Want,
        out: &mut Props,
    ) -> Result<()> {
        SCRATCH.with_borrow_mut(|s| self.fill(t, p, x, phase, want, out, s))
    }

    /// From GERG's own heat capacities, to the crate's reference state.
    fn ideal_gas(&self, t: f64, p: f64, x: &[f64]) -> Result<(f64, f64)> {
        let (mut h, mut s) = (0.0, -R_GERG * (p / P_REF).ln());
        for (curves, &x) in self.cp.iter().zip(x) {
            if x > 0.0 {
                s -= R_GERG * x * x.ln();
                for curve in curves {
                    h += x * curve.integral(T_REF, t);
                    s += x * curve.integral_over_t(T_REF, t);
                }
            }
        }
        Ok((h, s))
    }

    fn gas_constant(&self) -> f64 {
        R_GERG
    }
}
