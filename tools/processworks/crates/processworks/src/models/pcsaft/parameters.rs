//! The published constants of PC-SAFT, taken from the parameter files of the FeOs library (MIT or Apache-2.0). The
//! lists of 2001 and 2002 are the same in those of Clapeyron.jl and CoolProp (both MIT), where the interactions of 2001
//! are from. The dipolar list could be compared in part: CoolProp has 219.15 K for diethyl ether and 3.4269 Å for
//! propyl methanoate.

use super::Parameters;
use crate::models::association::{Bonding, Scheme};

/// The constants of the compound with this CAS number.
pub fn of(cas: &str) -> Option<Parameters> {
    if let Some((_, [segments, diameter, energy, volume, bond])) =
        BONDING.iter().find(|r| r.0 == cas)
    {
        return Some(Parameters {
            segments: *segments,
            diameter: *diameter,
            energy: *energy,
            dipole: 0.0,
            bonding: Some(Bonding {
                scheme: Scheme::TwoB,
                energy: *bond,
                volume: *volume,
            }),
        });
    }
    let plain = PLAIN
        .iter()
        .map(|(cas, [m, s, e])| (cas, [*m, *s, *e, 0.0]));
    plain
        .chain(DIPOLAR.iter().map(|(cas, p)| (cas, *p)))
        .find(|(c, _)| **c == cas)
        .map(|(_, [segments, diameter, energy, dipole])| Parameters {
            segments,
            diameter,
            energy,
            dipole,
            bonding: None,
        })
}

/// The interaction of two compounds, by CAS number; zero if none was published with the constants here.
pub fn interaction(a: &str, b: &str) -> f64 {
    INTERACTIONS
        .iter()
        .find(|(c, d, _)| (*c, *d) == (a, b) || (*c, *d) == (b, a))
        .map_or(0.0, |r| r.2)
}

/// Spheres, their diameter (Å) and energy (K): Gross and Sadowski, Ind. Eng. Chem. Res. 40 (2001) 1244, table 2,
/// but for the compounds that have a dipole below.
const PLAIN: &[(&str, [f64; 3])] = &[
    ("74-82-8", [1.0, 3.7039, 150.03]),      // methane
    ("74-84-0", [1.6069, 3.5206, 191.42]),   // ethane
    ("74-98-6", [2.002, 3.6184, 208.11]),    // propane
    ("106-97-8", [2.3316, 3.7086, 222.88]),  // butane
    ("109-66-0", [2.6896, 3.7729, 231.2]),   // pentane
    ("110-54-3", [3.0576, 3.7983, 236.77]),  // hexane
    ("142-82-5", [3.4831, 3.8049, 238.4]),   // heptane
    ("111-65-9", [3.8176, 3.8373, 242.78]),  // octane
    ("111-84-2", [4.2079, 3.8448, 244.51]),  // nonane
    ("124-18-5", [4.6627, 3.8384, 243.87]),  // decane
    ("1120-21-4", [4.9082, 3.8893, 248.82]), // undecane
    ("112-40-3", [5.306, 3.8959, 249.21]),   // dodecane
    ("629-50-5", [5.6877, 3.9143, 249.78]),  // tridecane
    ("629-59-4", [5.9002, 3.9396, 254.21]),  // tetradecane
    ("629-62-9", [6.2855, 3.9531, 254.14]),  // pentadecane
    ("544-76-3", [6.6485, 3.9552, 254.7]),   // hexadecane
    ("629-78-7", [6.9809, 3.9675, 255.65]),  // heptadecane
    ("593-45-3", [7.3271, 3.9668, 256.2]),   // octadecane
    ("629-92-5", [7.7175, 3.9721, 256.0]),   // nonadecane
    ("112-95-8", [7.9849, 3.9869, 257.75]),  // eicosane
    ("75-28-5", [2.2616, 3.7574, 216.53]),   // isobutane
    ("78-78-4", [2.562, 3.8296, 230.75]),    // isopentane
    ("463-82-1", [2.3543, 3.955, 225.69]),   // neopentane
    ("107-83-5", [2.9317, 3.8535, 235.58]),  // 2-methylpentane
    ("75-83-2", [2.6008, 4.0042, 243.51]),   // 2,2-dimethylbutane
    ("79-29-8", [2.6853, 3.9545, 246.07]),   // 2,3-dimethylbutane
    ("96-14-0", [2.8852, 3.8605, 240.48]),   // 3-methylpentane
    ("591-76-4", [3.3478, 3.8612, 237.42]),  // 2-methylhexane
    ("287-92-3", [2.3655, 3.7114, 265.83]),  // cyclopentane
    ("110-82-7", [2.5303, 3.8499, 278.11]),  // cyclohexane
    ("96-37-7", [2.613, 3.8253, 265.12]),    // methylcyclopentane
    ("108-87-2", [2.6637, 3.9993, 282.33]),  // methylcyclohexane
    ("1640-89-7", [2.9062, 3.8873, 270.5]),  // ethylcyclopentane
    ("1678-91-7", [2.8256, 4.1039, 294.04]), // ethylcyclohexane
    ("74-85-1", [1.593, 3.445, 176.47]),     // ethylene
    ("115-07-1", [1.9597, 3.5356, 207.19]),  // propylene
    ("106-98-9", [2.2864, 3.6431, 222.0]),   // 1-butene
    ("109-67-1", [2.6006, 3.7399, 231.99]),  // 1-pentene
    ("592-41-6", [2.9853, 3.7753, 236.81]),  // 1-hexene
    ("111-66-0", [3.7424, 3.8133, 243.02]),  // 1-octene
    ("142-29-0", [2.2934, 3.6668, 267.76]),  // cyclopentene
    ("71-43-2", [2.4653, 3.6478, 287.35]),   // benzene
    ("108-88-3", [2.8149, 3.7169, 285.69]),  // toluene
    ("100-41-4", [3.0799, 3.7974, 287.35]),  // ethylbenzene
    ("108-38-3", [3.1861, 3.7563, 283.98]),  // m-xylene
    ("95-47-6", [3.1362, 3.76, 291.05]),     // o-xylene
    ("106-42-3", [3.1723, 3.7781, 283.77]),  // p-xylene
    ("103-65-1", [3.3438, 3.8438, 288.13]),  // n-propylbenzene
    ("119-64-2", [3.3131, 3.875, 325.07]),   // tetralin
    ("104-51-8", [3.7662, 3.8727, 283.07]),  // n-butylbenzene
    ("92-52-4", [3.8877, 3.8151, 327.42]),   // biphenyl
    ("630-08-0", [1.3097, 3.2507, 92.15]),   // carbon monoxide
    ("7727-37-9", [1.2053, 3.313, 90.96]),   // nitrogen
    ("7440-37-1", [0.9285, 3.4784, 122.23]), // argon
    ("124-38-9", [2.0729, 2.7852, 169.21]),  // carbon dioxide
    ("7446-09-5", [2.8611, 2.6826, 205.35]), // sulfur dioxide
    ("7782-50-5", [1.5514, 3.3672, 265.67]), // chlorine
    ("75-15-0", [1.6919, 3.6172, 334.82]),   // carbon disulfide
    ("75-29-6", [2.4151, 3.6184, 251.47]),   // 2-chloropropane
    ("109-69-3", [2.8585, 3.6424, 258.66]),  // 1-chlorobutane
    ("108-90-7", [2.6485, 3.7533, 315.04]),  // chlorobenzene
    ("108-86-1", [2.6456, 3.836, 334.37]),   // bromobenzene
    ("108-21-4", [3.6084, 3.4818, 231.91]),  // isopropyl ethanoate
];

/// The same and the dipole moment (debye): Gross and Vrabec, AIChE J. 52 (2006) 1194.
const DIPOLAR: &[(&str, [f64; 4])] = &[
    ("67-64-1", [2.7447, 3.2742, 232.99, 2.88]),    // acetone
    ("78-93-3", [2.9835, 3.4239, 244.99, 2.78]),    // butanone
    ("107-87-9", [3.3537, 3.4942, 246.66, 2.7]),    // 2-pentanone
    ("96-22-0", [3.2786, 3.5159, 248.69, 2.82]),    // 3-pentanone
    ("123-38-6", [2.6001, 3.2872, 235.21, 2.72]),   // propanal
    ("123-72-8", [2.8825, 3.4698, 247.09, 2.72]),   // butanal
    ("107-31-3", [2.6225, 3.1095, 239.05, 1.77]),   // methyl methanoate
    ("109-94-4", [2.8338, 3.3316, 244.5, 1.93]),    // ethyl methanoate
    ("110-74-7", [3.1723, 3.4296, 245.64, 1.89]),   // propyl methanoate
    ("141-78-6", [3.506, 3.3177, 230.24, 1.78]),    // ethyl ethanoate
    ("109-60-4", [3.7658, 3.4289, 235.42, 1.78]),   // propyl ethanoate
    ("123-86-4", [3.9629, 3.5482, 242.27, 1.87]),   // n-butyl ethanoate
    ("554-12-1", [3.4442, 3.3255, 234.26, 1.85]),   // methyl propanoate
    ("105-37-3", [3.7954, 3.4169, 233.09, 1.74]),   // ethyl propanoate
    ("106-36-5", [4.0993, 3.4921, 235.38, 1.8]),    // propyl propanoate
    ("623-42-7", [3.642, 3.4535, 240.02, 2.03]),    // methyl butanoate
    ("115-10-6", [2.2634, 3.2723, 210.29, 1.3]),    // dimethyl ether
    ("540-67-0", [2.6425, 3.3794, 215.79, 1.17]),   // methyl ethyl ether
    ("557-17-5", [3.0004, 3.4602, 222.67, 1.107]),  // methyl n-propyl ether
    ("60-29-7", [2.9726, 3.5127, 219.53, 1.15]),    // diethyl ether
    ("67-68-5", [3.0243, 3.2427, 309.36, 3.96]),    // dimethyl sulfoxide
    ("7647-01-0", [1.5194, 2.9794, 203.32, 1.109]), // hydrogen chloride
    ("74-87-3", [1.807, 3.3034, 229.97, 1.896]),    // chloro methane
    ("75-00-3", [2.2207, 3.4335, 237.03, 2.05]),    // chloro ethane
];

/// Spheres, their diameter (Å) and energy (K), and the volume and energy (K) of a hydrogen bond between one acceptor
/// and one donor: Gross and Sadowski, Ind. Eng. Chem. Res. 41 (2002) 5510, table 1.
const BONDING: &[(&str, [f64; 5])] = &[
    ("67-56-1", [1.5255, 3.23, 188.9, 0.035176, 2899.5]), // methanol
    ("64-17-5", [2.3827, 3.1771, 198.24, 0.032384, 2653.4]), // ethanol
    ("71-23-8", [2.9997, 3.2522, 233.4, 0.015268, 2276.8]), // 1-propanol
    ("71-36-3", [2.7515, 3.6139, 259.59, 0.006692, 2544.6]), // 1-butanol
    ("71-41-0", [3.626, 3.4508, 247.28, 0.010319, 2252.1]), // 1-pentanol
    ("111-27-3", [3.5146, 3.6735, 262.32, 0.005747, 2538.9]), // 1-hexanol
    ("111-70-6", [4.3985, 3.545, 253.46, 0.001155, 2878.5]), // 1-heptanol
    ("111-87-5", [4.3555, 3.7145, 262.74, 0.002197, 2754.8]), // 1-octanol
    ("143-08-8", [4.6839, 3.7292, 263.64, 0.001427, 2941.9]), // 1-nonanol
    ("67-63-0", [3.0929, 3.2085, 208.42, 0.024675, 2253.9]), // 2-propanol
    ("75-85-4", [2.5487, 3.9053, 266.01, 0.001863, 2618.8]), // 2-methyl-2-butanol
    ("7732-18-5", [1.0656, 3.0007, 366.51, 0.034868, 2500.7]), // water
    ("74-89-5", [2.3967, 2.8906, 214.94, 0.095103, 684.3]), // methylamine
    ("75-04-7", [2.7046, 3.1343, 221.53, 0.017275, 854.7]), // ethylamine
    ("107-10-8", [2.4539, 3.5347, 250.52, 0.022674, 1028.1]), // 1-propylamine
    ("75-31-0", [2.5908, 3.4777, 231.8, 0.02134, 932.2]), // 2-propylamine
    ("62-53-3", [2.6607, 3.7021, 335.47, 0.074883, 1351.6]), // aniline
    ("64-19-7", [1.3403, 3.8582, 211.59, 0.07555, 3044.4]), // acetic acid
];

/// Fitted to binary mixtures in the papers of 2001 and 2002.
const INTERACTIONS: &[(&str, &str, f64)] = &[
    ("74-82-8", "106-97-8", 0.022),   // methane, butane
    ("74-82-8", "110-54-3", 0.021),   // methane, hexane
    ("74-82-8", "142-82-5", 0.016),   // methane, heptane
    ("74-82-8", "124-18-5", 0.056),   // methane, decane
    ("74-82-8", "75-28-5", 0.028),    // methane, isobutane
    ("74-82-8", "110-82-7", 0.045),   // methane, cyclohexane
    ("74-82-8", "71-43-2", 0.037),    // methane, benzene
    ("74-82-8", "108-88-3", 0.052),   // methane, toluene
    ("74-82-8", "119-64-2", 0.075),   // methane, tetralin
    ("74-82-8", "108-38-3", 0.045),   // methane, m-xylene
    ("7727-37-9", "74-85-1", 0.075),  // nitrogen, ethylene
    ("7727-37-9", "110-54-3", 0.119), // nitrogen, hexane
    ("74-85-1", "142-82-5", 0.018),   // ethylene, heptane
    ("74-85-1", "115-07-1", -0.001),  // ethylene, propylene
    ("74-98-6", "106-97-8", 0.003),   // propane, butane
    ("115-07-1", "75-28-5", -0.006),  // propylene, isobutane
    ("109-66-0", "142-82-5", 0.011),  // pentane, heptane
    ("124-38-9", "74-82-8", 0.065),   // carbon dioxide, methane
    ("124-38-9", "74-98-6", 0.109),   // carbon dioxide, propane
    ("124-38-9", "106-97-8", 0.12),   // carbon dioxide, butane
    ("124-38-9", "109-66-0", 0.143),  // carbon dioxide, pentane
    ("124-38-9", "142-82-5", 0.129),  // carbon dioxide, heptane
    ("124-38-9", "108-87-2", 0.144),  // carbon dioxide, methylcyclohexane
    ("74-82-8", "109-66-0", 0.024),   // methane, pentane
    ("67-56-1", "110-82-7", 0.051),   // methanol, cyclohexane
    ("67-56-1", "111-87-5", 0.02),    // methanol, 1-octanol
    ("64-17-5", "106-97-8", 0.028),   // ethanol, butane
    ("71-23-8", "71-43-2", 0.02),     // 1-propanol, benzene
    ("71-23-8", "100-41-4", 0.023),   // 1-propanol, ethylbenzene
    ("67-63-0", "71-43-2", 0.021),    // 2-propanol, benzene
    ("71-36-3", "106-97-8", 0.015),   // 1-butanol, butane
    ("71-41-0", "71-43-2", 0.0135),   // 1-pentanol, benzene
    ("7732-18-5", "71-41-0", 0.016),  // water, 1-pentanol
];
