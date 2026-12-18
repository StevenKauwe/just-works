//! English number words: cardinals, ordinals and years, as `num2words` spells them for misaki
//! (without the British "and").

const ONES: [&str; 20] = [
    "zero",
    "one",
    "two",
    "three",
    "four",
    "five",
    "six",
    "seven",
    "eight",
    "nine",
    "ten",
    "eleven",
    "twelve",
    "thirteen",
    "fourteen",
    "fifteen",
    "sixteen",
    "seventeen",
    "eighteen",
    "nineteen",
];
const TENS: [&str; 10] = [
    "", "", "twenty", "thirty", "forty", "fifty", "sixty", "seventy", "eighty", "ninety",
];
const SCALES: [&str; 6] = [
    "",
    "thousand",
    "million",
    "billion",
    "trillion",
    "quadrillion",
];

fn below_thousand(n: u64, out: &mut Vec<String>) {
    let (h, rest) = (n / 100, n % 100);
    if h > 0 {
        out.push(ONES[h as usize].into());
        out.push("hundred".into());
    }
    if rest > 0 {
        if rest < 20 {
            out.push(ONES[rest as usize].into());
        } else {
            out.push(TENS[(rest / 10) as usize].into());
            if rest % 10 > 0 {
                out.push(ONES[(rest % 10) as usize].into());
            }
        }
    }
}

/// `1234` → `one thousand two hundred thirty four`. Words, one per entry.
pub fn cardinal(n: u64) -> Vec<String> {
    if n == 0 {
        return vec!["zero".into()];
    }
    let mut groups = Vec::new();
    let mut m = n;
    while m > 0 {
        groups.push(m % 1000);
        m /= 1000;
    }
    let mut out = Vec::new();
    for (i, &g) in groups.iter().enumerate().rev() {
        if g == 0 {
            continue;
        }
        below_thousand(g, &mut out);
        if i > 0 {
            out.push(SCALES[i.min(SCALES.len() - 1)].into());
        }
    }
    out
}

/// `21` → `twenty first`.
pub fn ordinal(n: u64) -> Vec<String> {
    let mut words = cardinal(n);
    if let Some(last) = words.last_mut() {
        *last = match last.as_str() {
            "one" => "first".into(),
            "two" => "second".into(),
            "three" => "third".into(),
            "five" => "fifth".into(),
            "eight" => "eighth".into(),
            "nine" => "ninth".into(),
            "twelve" => "twelfth".into(),
            w if w.ends_with('y') => format!("{}ieth", &w[..w.len() - 1]),
            w => format!("{w}th"),
        };
    }
    words
}

/// A year: `1905` → `nineteen oh five`, `1900` → `nineteen hundred`, `2005` → `two thousand five`,
/// `2024` → `twenty twenty four`.
pub fn year(n: u64) -> Vec<String> {
    let (hi, lo) = (n / 100, n % 100);
    if n >= 10_000 || hi == 0 || n.is_multiple_of(1000) || (2000..2010).contains(&n) {
        return cardinal(n);
    }
    let mut out = cardinal(hi);
    if lo == 0 {
        out.push("hundred".into());
    } else {
        if lo < 10 {
            out.push("oh".into());
        }
        out.extend(cardinal(lo));
    }
    out
}

/// Each digit on its own: `007` → `zero zero seven`.
pub fn digits(s: &str) -> Vec<String> {
    s.chars()
        .filter_map(|c| c.to_digit(10))
        .map(|d| ONES[d as usize].to_string())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn j(v: Vec<String>) -> String {
        v.join(" ")
    }

    #[test]
    fn words() {
        assert_eq!(j(cardinal(0)), "zero");
        assert_eq!(j(cardinal(101)), "one hundred one");
        assert_eq!(j(cardinal(1_000_021)), "one million twenty one");
        assert_eq!(
            j(cardinal(45_312)),
            "forty five thousand three hundred twelve"
        );
        assert_eq!(j(ordinal(21)), "twenty first");
        assert_eq!(j(ordinal(40)), "fortieth");
        assert_eq!(j(ordinal(112)), "one hundred twelfth");
        assert_eq!(j(year(1905)), "nineteen oh five");
        assert_eq!(j(year(1900)), "nineteen hundred");
        assert_eq!(j(year(2000)), "two thousand");
        assert_eq!(j(year(2005)), "two thousand five");
        assert_eq!(j(year(2024)), "twenty twenty four");
        assert_eq!(j(digits("007")), "zero zero seven");
    }
}
