//! Examples worked out by the Rust, for the proofs' checker to work out with the model: the bits must be the same.
//!
//! The model is written from the Rust, so these test the writing, and that the doubles of the proofs are the machine's.

use crate::translate::literal;
use processworks::numeric;
use processworks::proved::balance::{self, Carried, Made};
use processworks::proved::bracket::{self, Bracket};
use processworks::proved::split::{self, Part};
use processworks::proved::{Near, sum};
use processworks::proved::{activity, cubic, curves, linear, phases, rates, rule, tables};
use std::fmt::Write;

fn bits(x: f64) -> u64 {
    // Which NaN an operation gives is the machine's choice.
    if x.is_nan() {
        f64::NAN.to_bits()
    } else {
        x.to_bits()
    }
}

/// A value as the model takes it, and as the list of numbers that stands for its bits.
trait Shown {
    fn given(&self) -> String;
    /// The name of what in `Bits.antt` lists the bits, and those.
    fn listed(&self) -> (&'static str, Vec<u64>);
}

impl Shown for f64 {
    fn given(&self) -> String {
        format!("(b {})", bits(*self))
    }
    fn listed(&self) -> (&'static str, Vec<u64>) {
        ("float", vec![bits(*self)])
    }
}

impl Shown for bool {
    fn given(&self) -> String {
        self.to_string()
    }
    fn listed(&self) -> (&'static str, Vec<u64>) {
        ("bool", vec![u64::from(*self)])
    }
}

impl Shown for Near {
    fn given(&self) -> String {
        format!(
            "(record {{ v = {}; e = {} }})",
            self.v.given(),
            self.e.given()
        )
    }
    fn listed(&self) -> (&'static str, Vec<u64>) {
        ("near", vec![bits(self.v), bits(self.e)])
    }
}

impl Shown for Bracket {
    fn given(&self) -> String {
        let fields = ["a", "b", "c", "fa", "fb", "fc", "d", "e"];
        let fields: Vec<_> = fields
            .iter()
            .zip(self.listed().1)
            .map(|(n, x)| format!("{n} = b {x}"))
            .collect();
        format!("(record {{ {} }})", fields.join("; "))
    }
    fn listed(&self) -> (&'static str, Vec<u64>) {
        let all = [
            self.a, self.b, self.c, self.fa, self.fb, self.fc, self.d, self.e,
        ];
        ("bracket", all.map(bits).to_vec())
    }
}

fn list<T>(items: &[T], item: impl Fn(&T) -> String) -> String {
    let items: String = items.iter().map(|x| item(x) + " ∷ ").collect();
    format!("({items}[])")
}

/// Numbers that look random and are the same everywhere.
struct Draw(u64);

impl Draw {
    fn next(&mut self) -> u64 {
        // splitmix64
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let z = (self.0 ^ (self.0 >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        let z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }
    /// Between 0 and 1.
    fn part(&mut self) -> f64 {
        (self.next() >> 11) as f64 / (1_u64 << 53) as f64
    }
    /// Any sign, and a size from 2⁻²⁰ to 2²⁰.
    fn double(&mut self) -> f64 {
        f64::from_bits(self.next() >> 12 | (1003 + self.next() % 40) << 52 | self.next() << 63)
    }
    /// Now and then one of the doubles where things go wrong.
    fn odd(&mut self) -> f64 {
        const ODD: [f64; 9] = [
            0.0,
            -0.0,
            1.0,
            f64::INFINITY,
            f64::NAN,
            1e300,
            -1e61,
            5e-324,
            1e-200,
        ];
        match self.next() as usize % 30 {
            i if i < ODD.len() => ODD[i],
            _ => self.double(),
        }
    }
    fn near(&mut self) -> Near {
        let v = self.odd();
        let e = if self.next().is_multiple_of(3) {
            0.0
        } else {
            v.abs() * self.part() * 1e-6
        };
        Near {
            v,
            e: if self.next().is_multiple_of(40) {
                f64::INFINITY
            } else {
                e
            },
        }
    }
}

struct Cases {
    text: String,
    count: usize,
}

impl Cases {
    fn case(&mut self, call: &str, gives: &dyn Shown) {
        let (as_bits, all) = gives.listed();
        let all = list(&all, u64::to_string);
        self.says(&format!("{as_bits} ({call})"), &all);
    }

    fn says(&mut self, left: &str, right: &str) {
        let n = self.count;
        self.count += 1;
        let _ = write!(
            self.text,
            "\n  case{n} : {left} ≡ {right}\n  case{n} = refl\n"
        );
    }
}

/// Fields that are doubles.
fn doubles(names: &[&'static str], values: &[f64]) -> Vec<(&'static str, String)> {
    let names = names.iter().copied();
    names.zip(values.iter().map(Shown::given)).collect()
}

/// `(record { name = value; … })`
fn record(fields: &[(&str, String)]) -> String {
    let fields: Vec<_> = fields.iter().map(|(n, v)| format!("{n} = {v}")).collect();
    format!("(record {{ {} }})", fields.join("; "))
}

type Form = (&'static str, [f64; 5], fn(&curves::Constants, f64) -> Near);

/// One or two of each formula.
fn formulas(cases: &mut Cases, draw: &mut Draw) {
    let t = 300.0 + 100.0 * draw.part();
    let at = t.given();
    let forms: [Form; 7] = [
        (
            "polynomial",
            [30.0, 0.05, -2e-5, 3e-9, -1e-13],
            curves::polynomial,
        ),
        (
            "aly_lee",
            [33.363, 26.79, 2610.5, 8.896, 1169.0],
            curves::aly_lee,
        ),
        (
            "exponential",
            [73.649, -7258.2, -7.3037, 4.1653e-6, 2.0],
            curves::exponential,
        ),
        ("antoine", [23.2, 3816.4, -46.1, 0.0, 0.0], curves::antoine),
        ("rackett", [1000.0, 0.26, 647.1, 0.28, 0.0], curves::rackett),
        ("power", [6e-3, 0.85, 71.5, -2162.0, 0.0], curves::power),
        (
            "offset",
            [0.11, -161.6, 0.83, -0.0114, 6.08e-6],
            curves::offset,
        ),
    ];
    let constants = |k: [f64; 5]| {
        let [a, b, c, d, e] = k;
        let given = record(&doubles(&["a", "b", "c", "d", "e"], &k));
        (curves::Constants { a, b, c, d, e }, given)
    };
    for (name, k, f) in forms {
        let (k, given) = constants(k);
        let guess = if name == "polynomial" { "" } else { " machine" };
        cases.case(&format!("Curves.{name}{guess} {given} {at}"), &f(&k, t));
    }
    let tc = 647.1;
    let (k, given) = constants([-7.86, 1.84, -11.8, -1.2, 0.0]);
    let pc = 22.06e6;
    let call = format!(
        "Curves.wagner machine {given} {} {} {at}",
        tc.given(),
        pc.given()
    );
    cases.case(&call, &curves::wagner(&k, tc, pc, t));
    let (k, given) = constants([17874.0, 35618.0, 19655.0, -9131.0, -31367.0]);
    let call = format!("Curves.density machine {given} {} {at}", tc.given());
    cases.case(&call, &curves::density(&k, tc, t));
    let (k, given) = constants([5.2e4, 0.32, -0.21, 0.26, 0.1]);
    let call = format!("Curves.watson machine {given} {} {at}", tc.given());
    cases.case(&call, &curves::watson(&k, tc, t));

    let orders: Vec<_> = (0..2)
        .map(|_| rates::Order {
            amount: draw.part() * 50.0,
            order: 1.0 + draw.part(),
        })
        .collect();
    let given = list(&orders, |o| {
        record(&doubles(&["amount", "order"], &[o.amount, o.order]))
    });
    let law = [1e5, 0.5, 5e4, t];
    let call = format!(
        "Rates.rate machine {} {given}",
        law.map(|x| x.given()).join(" ")
    );
    cases.case(&call, &rates::rate(law[0], law[1], law[2], law[3], &orders));
    let takings: Vec<_> = (0..3)
        .map(|_| rates::Taking {
            number: draw.part() - 0.5,
            ln_activity: -draw.part(),
            potential: draw.part() * 1e5,
        })
        .collect();
    let given = list(&takings, |s| {
        record(&doubles(
            &["number", "ln_activity", "potential"],
            &[s.number, s.ln_activity, s.potential],
        ))
    });
    cases.case(
        &format!("Rates.ln_k {given} {at}"),
        &rates::ln_k(&takings, t),
    );
    let limit = 20.0;
    let call = format!("Rates.settled {given} {at} {}", limit.given());
    cases.case(&call, &rates::settled(&takings, t, limit));

    let (x, ln_phi) = (draw.part(), -draw.part());
    let call = format!("Phases.escape machine {} {}", x.given(), ln_phi.given());
    cases.case(&call, &phases::escape(x, ln_phi));
    for limit in [1e-3, 1e-12] {
        let pair = phases::Both {
            x,
            ln_phi,
            x_other: x * 1.000_1,
            ln_phi_other: ln_phi - 1e-4,
        };
        let given = record(&doubles(
            &["x", "ln_phi", "x_other", "ln_phi_other"],
            &[pair.x, pair.ln_phi, pair.x_other, pair.ln_phi_other],
        ));
        let call = format!("Phases.equal machine ({given} ∷ []) {}", limit.given());
        cases.case(&call, &phases::equal(&[pair], limit));
        let shares = vec![
            phases::Share { phase: 0.3, x },
            phases::Share {
                phase: 0.7,
                x: x * 0.5,
            },
        ];
        let given = list(&shares, |s| {
            record(&doubles(&["phase", "x"], &[s.phase, s.x]))
        });
        let placed = phases::Placed {
            z: 0.65 * x + 1e-6,
            shares,
        };
        let given = record(&[("z", placed.z.given()), ("shares", given)]);
        let call = format!("Phases.places ({given} ∷ []) {}", limit.given());
        cases.case(&call, &phases::places(&[placed], limit));
        let whole = [x, 1.0 - x + 1e-6];
        let call = format!(
            "Phases.whole {} {}",
            list(&whole, Shown::given),
            limit.given()
        );
        cases.case(&call, &phases::whole(&whole, limit));
    }

    let about = |draw: &mut Draw| activity::About {
        x: draw.part(),
        tau: draw.part() * 2.0,
        alpha: 0.3,
    };
    let shown =
        |k: &activity::About| record(&doubles(&["x", "tau", "alpha"], &[k.x, k.tau, k.alpha]));
    let own = [about(draw), about(draw)];
    let centres: Vec<_> = (0..2)
        .map(|_| activity::Centre {
            x: draw.part(),
            tau: draw.part(),
            alpha: 0.3,
            about: vec![about(draw), about(draw)],
        })
        .collect();
    let given = list(&centres, |c| {
        let mut fields = doubles(&["x", "tau", "alpha"], &[c.x, c.tau, c.alpha]);
        fields.push(("about", list(&c.about, shown)));
        record(&fields)
    });
    let call = format!("Activity.ln_gamma machine {} {given}", list(&own, shown));
    cases.case(&call, &activity::ln_gamma(&own, &centres));

    let kinds = [
        cubic::Kind {
            x: 0.4,
            a: 0.25,
            tc: 190.6,
            kappa: 0.39,
            b: 2.68e-5,
        },
        cubic::Kind {
            x: 0.6,
            a: 2.0,
            tc: 425.1,
            kappa: 0.67,
            b: 7.24e-5,
        },
    ];
    let all: Vec<_> = kinds
        .iter()
        .map(|own| cubic::Among {
            own: *own,
            others: kinds
                .iter()
                .map(|kind| cubic::Other {
                    kind: *kind,
                    left: if kind == own { 1.0 } else { 0.98 },
                })
                .collect(),
        })
        .collect();
    let kind = |k: &cubic::Kind| {
        record(&doubles(
            &["x", "a", "tc", "kappa", "b"],
            &[k.x, k.a, k.tc, k.kappa, k.b],
        ))
    };
    let among = |a: &cubic::Among| {
        let others = list(&a.others, |o| {
            record(&[("kind", kind(&o.kind)), ("left", o.left.given())])
        });
        record(&[("own", kind(&a.own)), ("others", others)])
    };
    let root2 = std::f64::consts::SQRT_2;
    let shape = cubic::Shape {
        d1: 1.0 + root2,
        d2: 1.0 - root2,
    };
    let (v, p) = (2.3e-3, 1e6);
    let (given, given_shape) = (
        list(&all, among),
        record(&doubles(&["d1", "d2"], &[shape.d1, shape.d2])),
    );
    let call = format!("Cubic.pressure {given} {given_shape} {at} {}", v.given());
    let found = cubic::pressure(&all, shape, t, v);
    cases.case(&call, &found);
    for limit in [1e-3, 1e-15] {
        let call = format!(
            "Cubic.fits {given} {given_shape} {at} {} {} {}",
            v.given(),
            found.v.given(),
            limit.given()
        );
        cases.case(&call, &cubic::fits(&all, shape, t, v, found.v, limit));
    }
    let call = format!(
        "Cubic.ln_phi machine {given} {} {given_shape} {at} {} {}",
        among(&all[0]),
        v.given(),
        p.given()
    );
    cases.case(&call, &cubic::ln_phi(&all, &all[0], shape, t, v, p));

    for limit in [1e-3, 1e-15] {
        let equation = linear::Equation {
            terms: (0..3)
                .map(|_| linear::Term {
                    a: draw.double(),
                    x: draw.part(),
                })
                .collect(),
            b: 0.0,
        };
        let b = equation.terms.iter().map(|t| t.a * t.x).sum::<f64>() + 1e-5;
        let equation = linear::Equation { b, ..equation };
        let terms = list(&equation.terms, |t| {
            record(&doubles(&["a", "x"], &[t.a, t.x]))
        });
        let given = record(&[("terms", terms), ("b", b.given())]);
        let call = format!("Linear.solves ({given} ∷ []) {}", limit.given());
        cases.case(&call, &linear::solves(&[equation], limit));

        let c = [draw.part() * 0.1, draw.part() * 0.01, 0.2];
        let line = linear::Line {
            entries: [1.0, 0.0]
                .map(|one| linear::Entry {
                    products: c
                        .iter()
                        .map(|c| linear::Product {
                            c: *c,
                            a: one / 0.2 * (1.0 - c / 0.2).round(),
                        })
                        .collect(),
                    one,
                })
                .into(),
            inverse: c.to_vec(),
        };
        let entry = |e: &linear::Entry| {
            let products = list(&e.products, |p| record(&doubles(&["c", "a"], &[p.c, p.a])));
            record(&[("products", products), ("one", e.one.given())])
        };
        let given = record(&[
            ("entries", list(&line.entries, entry)),
            ("inverse", list(&line.inverse, Shown::given)),
        ]);
        let size = limit * 1e3;
        let call = format!(
            "Linear.inverts ({given} ∷ []) {} {}",
            size.given(),
            1.0.given()
        );
        cases.case(&call, &linear::inverts(&[line], size, 1.0));

        // A step of a method of second order, and of one that isn't: the midpoint rule with another middle
        for c in [0.5, 0.5 + limit] {
            let stages = [
                rule::Stage {
                    b: 0.0,
                    c: 0.0,
                    links: vec![],
                },
                rule::Stage {
                    b: 1.0,
                    c,
                    links: vec![rule::Link { a: c, c: 0.0 }],
                },
            ];
            let given = list(&stages, |s| {
                let links = list(&s.links, |l| record(&doubles(&["a", "c"], &[l.a, l.c])));
                record(&[("b", s.b.given()), ("c", s.c.given()), ("links", links)])
            });
            for limit in [limit, 0.2] {
                let call = format!("Rule.fourth {given} {}", limit.given());
                cases.case(&call, &rule::fourth(&stages, limit));
            }
        }

        let simpson = [(0.0, 1.0 / 6.0), (0.5, 4.0 / 6.0), (1.0, 1.0 / 6.0)];
        let simpson = simpson.map(|(x, w)| rule::Node { x, w });
        let integrals = [0_u32, 1, 2, 3].map(|n| rule::Integral {
            n,
            above: 1.0,
            under: f64::from(n) + 1.0,
        });
        let call = format!(
            "Rule.adds_up {} {} {}",
            list(&simpson, |n| record(&doubles(&["x", "w"], &[n.x, n.w]))),
            list(&integrals, |i| {
                record(&[
                    ("n", i.n.to_string()),
                    ("above", i.above.given()),
                    ("under", i.under.given()),
                ])
            }),
            limit.given()
        );
        cases.case(&call, &rule::adds_up(&simpson, &integrals, limit));
    }
}

/// `proofs/src/Cases.antt`. `steps` are the names of everything that the model defines.
pub fn cases(steps: &[String]) -> String {
    let mut cases = Cases {
        text: String::new(),
        count: 0,
    };
    let mut draw = Draw(1);
    for _ in 0..25 {
        let (x, y) = (draw.near(), draw.near());
        let (gx, gy) = (x.given(), y.given());
        cases.case(&format!("Near.add {gx} {gy}"), &(x + y));
        cases.case(&format!("Near.sub {gx} {gy}"), &(x - y));
        cases.case(&format!("Near.mul {gx} {gy}"), &(x * y));
        cases.case(&format!("Near.div {gx} {gy}"), &(x / y));
        cases.case(&format!("Near.sqrt {gx}"), &x.sqrt());
        cases.case(&format!("Near.minus {gx}"), &-x);
        cases.case(&format!("Near.within {gx} {}", y.v.given()), &x.within(y.v));
        cases.case(&format!("Near.positive {gx}"), &x.positive());
        cases.case(&format!("Near.nonnegative {gx}"), &x.nonnegative());
    }
    for _ in 0..6 {
        let x = Near {
            v: draw.part() * 40.0 - 20.0,
            e: draw.part() * 1e-9,
        };
        let y = Near {
            v: draw.double().abs(),
            e: draw.part() * 1e-9,
        };
        let z = Near {
            v: draw.part() * 4.0 - 2.0,
            e: 0.0,
        };
        cases.case(&format!("Near.exp machine {}", x.given()), &x.exp());
        cases.case(&format!("Near.ln machine {}", y.given()), &y.ln());
        cases.case(
            &format!("Near.powf machine {} {}", y.given(), z.given()),
            &y.powf(z),
        );
    }
    formulas(&mut cases, &mut draw);
    for n in 0..8 {
        let some = |draw: &mut Draw| (0..n).map(|_| draw.odd()).collect::<Vec<_>>();
        let (xs, limit) = (some(&mut draw), draw.double().abs());
        let given = list(&xs, Shown::given);
        cases.case(
            &format!("sum Near.exact {given}"),
            &sum(&xs, |x| processworks::proved::exact(*x)),
        );
        let carried: Vec<Carried> = (0..n)
            .map(|_| Carried {
                flow: draw.double(),
                share: draw.part(),
                per_mole: draw.odd(),
            })
            .collect();
        let (given_in, given_out) = (carried.split_at(n / 2).0, carried.split_at(n / 2).1);
        let show = |c: &[Carried]| {
            list(c, |c| {
                let (flow, share, per_mole) = (c.flow.given(), c.share.given(), c.per_mole.given());
                format!("record {{ flow = {flow}; share = {share}; per_mole = {per_mole} }}")
            })
        };
        let sides = format!("{} {} {given}", show(given_in), show(given_out));
        cases.case(
            &format!("Balance.missing {sides}"),
            &balance::missing(given_in, given_out, &xs),
        );
        cases.case(
            &format!("Balance.balances {sides} {}", limit.given()),
            &balance::balances(given_in, given_out, &xs, limit),
        );
        let heats: Vec<balance::Heat> = (0..n)
            .map(|_| balance::Heat {
                heat: draw.double(),
                t: 200.0 + 300.0 * draw.part(),
            })
            .collect();
        let given = list(&heats, |h| record(&doubles(&["heat", "t"], &[h.heat, h.t])));
        let sides = format!("{} {} {given}", show(given_in), show(given_out));
        let arisen = balance::arisen(given_in, given_out, &heats);
        cases.case(&format!("Balance.arisen {sides}"), &arisen);
        for limit in [0.0, arisen.size() * 2.0] {
            cases.case(
                &format!("Balance.spends {sides} {}", limit.given()),
                &balance::spends(given_in, given_out, &heats, limit),
            );
        }
        let made: Vec<Made> = (0..n)
            .map(|_| Made {
                rate: draw.double(),
                holds: draw.odd(),
            })
            .collect();
        let given = list(&made, |m| {
            format!(
                "record {{ rate = {}; holds = {} }}",
                m.rate.given(),
                m.holds.given()
            )
        });
        cases.case(&format!("Balance.atoms {given}"), &balance::atoms(&made));
        cases.case(
            &format!("Balance.keeps_atoms {given} {}", limit.given()),
            &balance::keeps_atoms(&made, limit),
        );

        let parts: Vec<Part> = (0..n)
            .map(|_| Part {
                z: draw.part(),
                k: draw.part() * 4.0,
            })
            .collect();
        let given = list(&parts, |p| {
            format!("record {{ z = {}; k = {} }}", p.z.given(), p.k.given())
        });
        let (lo, hi) = (draw.part() * 0.5, 0.5 + draw.part() * 0.5);
        cases.case(
            &format!("Split.residual {} {given}", lo.given()),
            &split::residual(lo, &parts),
        );
        cases.case(
            &format!("Split.traps {given} {} {}", lo.given(), hi.given()),
            &split::traps(&parts, lo, hi),
        );
    }
    for _ in 0..25 {
        let mut s = bracket::bracket(draw.double(), draw.double(), draw.double(), draw.double());
        (s.c, s.fc, s.e) = (draw.odd(), draw.odd(), draw.odd());
        let (tol, fb) = (draw.part() * 1e-3, draw.odd());
        let (given, tol_given) = (s.given(), tol.given());
        cases.case(&format!("Bracket.ready {given}"), &bracket::ready(s));
        cases.case(
            &format!("Bracket.closed {given} {tol_given}"),
            &bracket::closed(s, tol),
        );
        cases.case(
            &format!("Bracket.next {given} {tol_given}"),
            &bracket::next(s, tol),
        );
        cases.case(
            &format!("Bracket.told {given} {}", fb.given()),
            &bracket::told(s, fb),
        );
        cases.case(
            &format!("Bracket.opposite {} {}", s.fb.given(), fb.given()),
            &bracket::opposite(s.fb, fb),
        );
    }
    for (a, b, c) in [(0.0, 2.0, 2.0), (-1.0, 9.0, 0.3), (0.5, 40.0, 19.0)] {
        // The whole search for where x³ is c.
        let found = numeric::root("a cube", a, b, 1e-9, |x| Ok(x * x * x - c)).unwrap_or(f64::NAN);
        let f = |x: f64| x * x * x - c;
        let start = bracket::bracket(a, b, f(a), f(b));
        cases.says(
            &format!(
                "found (search (λ x. x ⊗ x ⊗ x ⊖ {}) {} {} 200)",
                c.given(),
                1e-9.given(),
                start.given()
            ),
            &list(&[found.to_bits()], u64::to_string),
        );
    }
    let uses: String = crate::MODULES
        .iter()
        .map(|m| m[..1].to_uppercase() + &m[1..])
        .map(|m| format!("use Proofs.Code.{m} as {m}\n"))
        .collect();
    let head = format!(
        "-- Written by `just processworks prove`: what the Rust makes of some examples, bit for bit, worked out again here.\n\n\
        from Proofs.Bits use b, bool, bracket, float, found, halvings, logarithm, machine, near\n\
        {uses}from Proofs.Ieee use every, if_, false, true, ◌⊕◌, ◌⊖◌, ◌⊗◌\nfrom Proofs.Sum use sum\nfrom Proofs.Theorems.Bracket use search\n\
        from std.List use [], ◌∷◌\nfrom std.Path use refl, ◌≡◌\n"
    );
    let steps = steps.join(" ");
    format!(
        "{head}\nmod _ where\n  unfolding\n    b bool bracket every float found halvings logarithm near search sum {steps}\n{}",
        cases.text
    )
}

fn signed(x: f64) -> String {
    if x < 0.0 {
        format!("(neg {})", literal(-x))
    } else {
        literal(x)
    }
}

/// `proofs/src/Constants.antt`: what the rules that step through time and add up curves are made of.
pub fn constants() -> String {
    let nodes = |nodes: &[rule::Node]| {
        list(nodes, |n| {
            format!(
                "\n    record {{ x = {}; w = {} }}",
                signed(n.x),
                signed(n.w)
            )
        })
    };
    // The integrals of xⁿ from -1 or 0 to 1.
    let integrals = |from: f64, all: std::ops::Range<u32>| {
        let all: Vec<u32> = all.collect();
        list(&all, |n| {
            let above = 1.0 - from.powi(*n as i32 + 1);
            let under = f64::from(n + 1);
            format!(
                "\n    record {{ n = {n}; above = {}; under = {} }}",
                signed(above),
                signed(under)
            )
        })
    };
    let stages = list(&tables::stages(), |s| {
        let links = list(&s.links, |l| {
            format!("record {{ a = {}; c = {} }}", signed(l.a), signed(l.c))
        });
        format!(
            "\n    record {{ b = {}; c = {}; links = {links} }}",
            signed(s.b),
            signed(s.c)
        )
    });
    let mut out = "-- Written from crates/processworks/src/proved/tables.rs by `just processworks prove`: change that, not this.\n\n\
        from Proofs.Code.Rule use Integral, Node, Stage\nfrom Proofs.Ieee use Float, down, up\n\
        from RattleIeee.Float use neg\nfrom std.List use List, [], ◌∷◌\n"
        .to_string();
    for (name, of, value) in [
        ("gauss", "List Node", nodes(&tables::gauss())),
        ("gauss_integrals", "List Integral", integrals(-1.0, 0..16)),
        ("step", "List Node", nodes(&tables::step())),
        ("step_integrals", "List Integral", integrals(0.0, 0..4)),
        ("stages", "List Stage", stages),
        ("error", "List Node", nodes(&tables::error())),
        (
            "no_integrals",
            "List Integral",
            list(&[0_u32, 1, 2], |n| {
                format!("record {{ n = {n}; above = (up 0 0); under = (up 1 0) }}")
            }),
        ),
        ("plain", "List Node", nodes(&tables::plain())),
        ("plain_integrals", "List Integral", integrals(0.0, 0..2)),
        ("plain_share", "Float", signed(tables::PLAIN)),
    ] {
        let _ = write!(out, "\nabbrev pub {name} : {of}\n{name} = {value}\n");
    }
    out
}
