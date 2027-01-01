//! Examples worked out by the Rust, for the proofs' checker to work out with the model: the bits must be the same.
//!
//! The model is written from the Rust, so these test the writing, and that the doubles of the proofs are the machine's.

use processworks::numeric;
use processworks::proved::balance::{self, Carried, Made};
use processworks::proved::bracket::{self, Bracket};
use processworks::proved::split::{self, Part};
use processworks::proved::{Near, halvings, sum};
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
            "\ncase{n} : {left} ≡ {right}\nunfolding every-step\ncase{n} = refl\n"
        );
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
        cases.case(
            &format!("Near.exp (guessing (b 0) {}) {}", halvings(x.v), x.given()),
            &x.exp(),
        );
        // A guess of the logarithm that is the same everywhere, unlike the platform's.
        let guess = draw.part() * 4.0 - 2.0;
        let y = Near {
            v: Near {
                v: guess * (1.0 + 1e-12),
                e: 0.0,
            }
            .exp()
            .v,
            e: draw.part() * 1e-9,
        };
        let call = format!(
            "Near.ln_near (guessing (b 0) {}) {} {}",
            halvings(guess),
            y.given(),
            guess.given()
        );
        cases.case(&call, &y.ln_near(guess));
    }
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
    let head = "-- Written by `just processworks prove`: what the Rust makes of some examples, bit for bit, worked out again here.\n\n\
        from Proofs.Bits use b, bool, bracket, float, found, guessing, near\n\
        use Proofs.Code.Balance as Balance\nuse Proofs.Code.Bracket as Bracket\nuse Proofs.Code.Near as Near\nuse Proofs.Code.Split as Split\n\
        from Proofs.Ieee use every, if_, false, true, ◌⊕◌, ◌⊖◌, ◌⊗◌\nfrom Proofs.Sum use sum\nfrom Proofs.Theorems.Bracket use search\n\
        from std.List use [], ◌∷◌\nfrom std.Path use refl, ◌≡◌\n";
    let steps = format!(
        "b bool bracket every float found guessing near search sum {}",
        steps.join(" ")
    );
    head.to_string() + &cases.text.replace("every-step", &steps)
}
