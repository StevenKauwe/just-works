//! Parameters for how compounds act on one another, by CAS number: what the mixture models are fed with.
//!
//! Pair tables answer in the order asked: `nrtl(a, b)` and `nrtl(b, a)` hold the same numbers, swapped. `None` means
//! that no open table has the pair, which is not the same as zero. `scripts/compounds.py` makes the tables and says
//! where they are from.

use std::{collections::HashMap, sync::OnceLock};

use crate::compounds::{extra, number};
use crate::models::association::{Bonding, Scheme};
use crate::models::pcsaft::Parameters as SaftParameters;

/// NRTL: `τ_ij = b_ij/(R T)`, `b` in J/mol, and the non-randomness `alpha`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Nrtl {
    pub b12: f64,
    pub b21: f64,
    pub alpha: f64,
}

/// UNIQUAC: `ln τ_ij = b_ij/(R T)`, `b` in J/mol, to go with the `r` and `q` of [`uniquac_rq`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Uniquac {
    pub b12: f64,
    pub b21: f64,
}

/// Wilson: `ln Λ_ij = a_ij + b_ij/(R T)`, `b` in J/mol. `a_ij` is `ln(V_j/V_i)` of the liquid volumes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Wilson {
    pub a12: f64,
    pub a21: f64,
    pub b12: f64,
    pub b21: f64,
}

/// A UNIFAC subgroup: its number, the main group it acts as, and its volume and surface.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Subgroup {
    pub id: u16,
    pub main: u16,
    pub r: f64,
    pub q: f64,
    pub name: &'static str,
}

type Pairs<T> = HashMap<(&'static str, &'static str), T>;

#[derive(Default)]
struct Tables {
    pr: Pairs<f64>,
    srk: Pairs<f64>,
    saft: HashMap<&'static str, SaftParameters>,
    saft_pairs: Pairs<SaftPair>,
    cpa: HashMap<&'static str, [f64; 3]>,
    nrtl: Pairs<Nrtl>,
    uniquac: Pairs<Uniquac>,
    wilson: Pairs<Wilson>,
}

#[derive(Default)]
struct Unifac {
    groups: Vec<Subgroup>,
    a: HashMap<(u16, u16), f64>,
}

/// What was fitted for a pair of compounds to go with [`saft`]'s constants.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct SaftPair {
    pub k: f64,
    /// The relative volume of a hydrogen bond between them and its energy over `k`, K.
    pub bond: Option<(f64, f64)>,
}

/// `k_ij` of the Peng–Robinson equation.
pub fn pr(cas_a: &str, cas_b: &str) -> Option<f64> {
    either(&tables().pr, cas_a, cas_b, |k| k)
}

/// `k_ij` of Soave's equation.
pub fn srk(cas_a: &str, cas_b: &str) -> Option<f64> {
    either(&tables().srk, cas_a, cas_b, |k| k)
}

/// The constants of PCP-SAFT for a compound by Esper et al. (Ind. Eng. Chem. Res. 62 (2023) 15300).
pub fn saft(cas: &str) -> Option<SaftParameters> {
    tables().saft.get(cas).copied()
}

/// The interaction of two compounds with those constants, by Rehner et al. (Int. J. Thermophys. 44 (2023) 179).
pub fn saft_pair(cas_a: &str, cas_b: &str) -> Option<SaftPair> {
    either(&tables().saft_pairs, cas_a, cas_b, |p| p)
}

/// CPA's `a` (Pa m⁶/mol²), `b` (dm³/mol) and `c` of a compound that doesn't bond with itself, fitted to the vapour
/// pressure and the liquid density here.
pub fn cpa(cas: &str) -> Option<[f64; 3]> {
    tables().cpa.get(cas).copied()
}

pub fn nrtl(cas_a: &str, cas_b: &str) -> Option<Nrtl> {
    either(&tables().nrtl, cas_a, cas_b, |p| Nrtl {
        b12: p.b21,
        b21: p.b12,
        ..p
    })
}

pub fn uniquac(cas_a: &str, cas_b: &str) -> Option<Uniquac> {
    either(&tables().uniquac, cas_a, cas_b, |p| Uniquac {
        b12: p.b21,
        b21: p.b12,
    })
}

pub fn wilson(cas_a: &str, cas_b: &str) -> Option<Wilson> {
    either(&tables().wilson, cas_a, cas_b, |p| Wilson {
        a12: p.a21,
        a21: p.a12,
        b12: p.b21,
        b21: p.b12,
    })
}

/// UNIQUAC's volume `r` and surface `q` of a compound: tabulated, or else the sums over its UNIFAC groups.
pub fn uniquac_rq(cas: &str) -> Option<(f64, f64)> {
    if let Some([r, q]) = extra(cas)?.uniquac {
        return Some((r, q));
    }
    unifac_groups(cas)?
        .iter()
        .try_fold((0.0, 0.0), |(r, q), &(id, count)| {
            let (g, n) = (unifac_subgroup(id)?, f64::from(count));
            Some((r + n * g.r, q + n * g.q))
        })
}

/// The liquid molar volume that goes with Wilson's equation, m³/mol.
pub fn wilson_volume(cas: &str) -> Option<f64> {
    extra(cas)?.wilson_volume
}

/// `κ1, κ2, κ3` of Stryjek and Vera's second modification of Peng–Robinson (Can. J. Chem. Eng. 64 (1986) 820),
/// fitted to the vapour pressures here: `κ = κ0 + [κ1 + κ2 (κ3 − Tr)(1 − √Tr)](1 + √Tr)(0.7 − Tr)`.
pub fn prsv2(cas: &str) -> Option<[f64; 3]> {
    extra(cas)?.prsv2
}

/// The UNIFAC subgroups of a compound and how many of each; `None` when it can't be built from them.
pub fn unifac_groups(cas: &str) -> Option<&'static [(u16, u16)]> {
    let groups = &extra(cas)?.groups;
    (!groups.is_empty()).then_some(groups)
}

/// Every UNIFAC subgroup, by number.
pub fn unifac_subgroups() -> &'static [Subgroup] {
    &unifac().groups
}

pub fn unifac_subgroup(id: u16) -> Option<&'static Subgroup> {
    let groups = unifac_subgroups();
    let i = groups.binary_search_by_key(&id, |g| g.id).ok()?;
    Some(&groups[i])
}

/// `a_mn` between two main groups, K, in `Ψ_mn = exp(−a_mn/T)`: those of UNIFAC 2.0 (Hayer et al., Chem. Eng. J. 504
/// (2025) 158667), which go with the original UNIFAC's equations and have a value for every pair of groups.
pub fn unifac_a(m: u16, n: u16) -> Option<f64> {
    unifac().a.get(&(m, n)).copied()
}

fn either<T: Copy>(pairs: &Pairs<T>, a: &str, b: &str, swap: impl Fn(T) -> T) -> Option<T> {
    let given = pairs.get(&(a, b)).copied();
    given.or_else(|| pairs.get(&(b, a)).copied().map(swap))
}

fn tables() -> &'static Tables {
    static TABLES: OnceLock<Tables> = OnceLock::new();
    TABLES.get_or_init(|| {
        let mut t = Tables::default();
        for (kind, rest) in lines(include_str!("data/pairs.txt")) {
            if let "saft" | "cpa" = kind {
                let v: Vec<f64> = rest[1..].iter().map(|x| number(x)).collect();
                match v[..] {
                    [a, b, c] => {
                        t.cpa.insert(rest[0], [a, b, c]);
                    }
                    _ => {
                        t.saft.insert(rest[0], saft_constants(&v));
                    }
                }
                continue;
            }
            let pair = (rest[0], rest[1]);
            let v: Vec<f64> = rest[2..].iter().map(|x| number(x)).collect();
            match (kind, &v[..]) {
                ("srk", &[k]) => {
                    t.srk.insert(pair, k);
                }
                ("saft-k", &[k]) => t.saft_pairs.entry(pair).or_default().k = k,
                ("saft-ab", &[volume, energy]) => {
                    t.saft_pairs.entry(pair).or_default().bond = Some((volume, energy));
                }
                ("pr", &[k]) => {
                    t.pr.insert(pair, k);
                }
                ("nrtl", &[b12, b21, alpha]) => {
                    t.nrtl.insert(pair, Nrtl { b12, b21, alpha });
                }
                ("uniquac", &[b12, b21]) => {
                    t.uniquac.insert(pair, Uniquac { b12, b21 });
                }
                ("wilson", &[a12, a21, b12, b21]) => {
                    t.wilson.insert(pair, Wilson { a12, a21, b12, b21 });
                }
                _ => unreachable!("scripts/compounds.py writes only these"),
            }
        }
        t
    })
}

fn saft_constants(v: &[f64]) -> SaftParameters {
    let (donors, acceptors) = (v[4] as u8, v[5] as u8);
    SaftParameters {
        segments: v[0],
        diameter: v[1],
        energy: v[2],
        dipole: v[3],
        bonding: (donors + acceptors > 0).then_some(Bonding {
            scheme: Scheme::Sites { donors, acceptors },
            energy: v[7],
            volume: v[6],
        }),
    }
}

fn unifac() -> &'static Unifac {
    static UNIFAC: OnceLock<Unifac> = OnceLock::new();
    UNIFAC.get_or_init(|| {
        let mut u = Unifac::default();
        for (kind, rest) in lines(include_str!("data/unifac.txt")) {
            let (first, second) = (number(rest[0]), number(rest[1]));
            if kind == "a" {
                u.a.insert((first, second), number(rest[2]));
            } else {
                u.groups.push(Subgroup {
                    id: first,
                    main: second,
                    r: number(rest[2]),
                    q: number(rest[3]),
                    name: rest[4],
                });
                u.a.insert((second, second), 0.0);
            }
        }
        u
    })
}

/// Each line's first word and the rest of them.
fn lines(text: &'static str) -> impl Iterator<Item = (&'static str, Vec<&'static str>)> {
    text.lines()
        .filter_map(|line| line.split_once(' '))
        .filter(|&(kind, _)| kind != "#")
        .map(|(kind, rest)| (kind, rest.split(' ').collect()))
}
