//! "Did you mean": the closest of the names there are.

/// `" (did you mean \"feed\"?)"` when one of `known` is close to `name`, else nothing.
pub(crate) fn suggest<'a>(name: &str, known: impl IntoIterator<Item = &'a str>) -> String {
    let wanted: Vec<char> = name.to_lowercase().chars().take(64).collect();
    let allowed = 1 + wanted.len() / 4;
    known
        .into_iter()
        .map(|k| (distance(&wanted, k), k))
        .min_by_key(|(d, _)| *d)
        .filter(|(d, _)| *d <= allowed && *d < wanted.len())
        .map_or_else(String::new, |(_, k)| format!(" (did you mean \"{k}\"?)"))
}

/// How many letters to add, drop or change (Levenshtein), whatever their case.
fn distance(a: &[char], b: &str) -> usize {
    let mut row: Vec<usize> = (0..=a.len()).collect();
    for (i, y) in b.to_lowercase().chars().enumerate() {
        let mut corner = row[0];
        row[0] = i + 1;
        for (j, x) in a.iter().enumerate() {
            let change = corner + usize::from(*x != y);
            corner = row[j + 1];
            row[j + 1] = change.min(corner + 1).min(row[j] + 1);
        }
    }
    row[a.len()]
}

#[cfg(test)]
mod tests {
    use super::suggest;

    #[test]
    fn only_close_names_are_suggested() {
        assert_eq!(
            suggest("recyle", ["feed", "recycle"]),
            " (did you mean \"recycle\"?)"
        );
        assert_eq!(suggest("top", ["feed", "recycle"]), "");
        assert_eq!(suggest("a", ["b"]), "");
    }
}
