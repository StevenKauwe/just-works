//! __summary__

/// The text without spaces and tabs at the ends of its lines. An example: put what the tool does in its place.
pub fn tidy(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for line in text.split_inclusive('\n') {
        out.push_str(line.trim_end_matches([' ', '\t', '\n']));
        if line.ends_with('\n') {
            out.push('\n');
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn line_ends_lose_their_spaces_and_nothing_else() {
        assert_eq!(tidy("  a b \t\n\n c "), "  a b\n\n c");
        assert_eq!(tidy(""), "");
    }
}
