use super::*;
use crate::words::{one_slip, words};

const PAGES: &str = include_str!("../tests/data/pages.json");

fn index() -> Index {
    Index::build(serde_json::from_str(PAGES).unwrap())
}

fn page(url: &str, title: &str, text: &str) -> Page {
    Page {
        url: url.into(),
        title: title.into(),
        text: text.into(),
    }
}

fn found(index: &Index, query: &str) -> Vec<String> {
    let results = index.search(query, 100);
    assert_eq!(results.total, results.hits.len());
    results.hits.into_iter().map(|h| h.url).collect()
}

fn terms(text: &str) -> Vec<String> {
    words(text).map(|w| w.term).collect()
}

#[test]
fn words_are_folded() {
    assert_eq!(
        terms("The CRÈME\u{a0}fraîche, don't & don’t — ﬁne!"),
        ["the", "creme", "fraiche", "dont", "dont", "fine"]
    );
    // The same word composed and decomposed.
    assert_eq!(terms("caf\u{e9}"), terms("cafe\u{301}"));
    assert_eq!(terms("9.30 well-known"), ["9.30", "well", "known"]);
    assert_eq!(terms("東京"), ["東", "京"]);
    // A Hindi vowel sign is part of the word, not an accent.
    assert_ne!(terms("की"), terms("का"));
    assert!(terms(" … — !").is_empty());
}

#[test]
fn words_know_where_they_stand() {
    let text = "Une crème, s'il";
    let spans: Vec<&str> = words(text).map(|w| &text[w.start..w.end]).collect();
    assert_eq!(spans, ["Une", "crème", "s'il"]);
}

#[test]
fn a_slip_is_one_letter() {
    let slip = |a: &str, b: &str| one_slip(&a.chars().collect::<Vec<_>>(), b);
    for (a, b) in [
        ("bread", "bread"),
        ("bred", "bread"),
        ("breadd", "bread"),
        ("broad", "bread"),
        ("braed", "bread"),
        ("read", "bread"),
        ("brea", "bread"),
        ("тепо", "тепло"),
    ] {
        assert!(slip(a, b), "{a} {b}");
        assert!(slip(b, a), "{b} {a}");
    }
    for (a, b) in [
        ("bead", "breads"),
        ("beard", "bread"),
        ("daerb", "bread"),
        ("abcd", "badc"),
        ("bread", ""),
    ] {
        assert!(!slip(a, b), "{a} {b}");
        assert!(!slip(b, a), "{b} {a}");
    }
}

#[test]
fn every_word_has_to_match() {
    let index = index();
    assert_eq!(found(&index, "honey"), ["/pears"]);
    assert_eq!(found(&index, "honey walnuts"), ["/pears"]);
    assert!(found(&index, "honey lentils").is_empty());
    assert!(found(&index, "").is_empty());
    assert!(found(&index, "?!").is_empty());
    assert!(found(&index, "zzzz").is_empty());
}

#[test]
fn case_accents_and_scripts() {
    let index = index();
    assert_eq!(found(&index, "CREME fraiche"), ["/pears"]);
    assert_eq!(found(&index, "dont"), ["/garden"]);
    assert_eq!(found(&index, "тепло"), ["/hours"]);
    assert_eq!(found(&index, "東京"), ["/hours"]);
}

#[test]
fn a_title_counts_for_more() {
    // Both have bread once, but one in its title.
    assert_eq!(found(&index(), "bread"), ["/bread", "/soup"]);
}

#[test]
fn a_page_about_a_word_beats_one_full_of_it() {
    let index = Index::build(vec![
        page("/full", "Tea and cake", &"tea ".repeat(50)),
        page("/about", "Tea", "What tea is and how to make it."),
    ]);
    assert_eq!(found(&index, "tea"), ["/about", "/full"]);
}

#[test]
fn the_word_itself_beats_a_longer_one() {
    let index = Index::build(vec![
        page("/long", "", "a baker here"),
        page("/exact", "", "we bake here"),
        page("/neither", "", "nothing at all"),
    ]);
    assert_eq!(found(&index, "bake"), ["/exact", "/long"]);
    assert_eq!(found(&index, "bak"), ["/long", "/exact"]);
}

#[test]
fn slips_are_a_last_resort() {
    let index = index();
    assert_eq!(found(&index, "lentl"), ["/soup"]);
    assert_eq!(found(&index, "hnoey"), ["/pears"]);
    // Too short to guess at: "oen" could be anything.
    assert!(found(&index, "oen").is_empty());
    // "open" is there, so "oven" is not offered.
    assert_eq!(found(&index, "open"), ["/hours"]);
}

#[test]
fn rarer_words_and_shorter_pages_rank_higher() {
    let index = Index::build(vec![
        page(
            "/long",
            "",
            "tea with milk and sugar and a biscuit on the side",
        ),
        page("/short", "", "tea with milk"),
        page("/none", "", "coffee"),
    ]);
    assert_eq!(found(&index, "tea"), ["/short", "/long"]);
    let score = |query| index.search(query, 1).hits[0].score;
    assert!(score("biscuit") > score("tea"));
}

#[test]
fn a_limit_keeps_the_best_and_the_count() {
    let results = index().search("bread", 1);
    assert_eq!(results.total, 2);
    assert_eq!(results.hits.len(), 1);
    assert_eq!(results.hits[0].url, "/bread");
}

#[test]
fn a_very_long_query_is_cut() {
    let words: Vec<String> = (0..40).map(|i| format!("w{i:02}")).collect();
    let index = Index::build(vec![page("/", "", &words[..MAX_QUERY_WORDS].join(" "))]);
    assert_eq!(found(&index, &words.join(" ")), ["/"]);
}

#[test]
fn snippets_mark_what_matched() {
    let results = index().search("bake honey", 1);
    let marked: Vec<&str> = results.hits[0]
        .snippet
        .iter()
        .filter(|p| p.hit)
        .map(|p| p.text.as_str())
        .collect();
    assert_eq!(marked, ["honey", "bake"]);
    let whole: String = results.hits[0]
        .snippet
        .iter()
        .map(|p| p.text.as_str())
        .collect();
    assert_eq!(
        whole,
        "Halve the pears, add honey and walnuts, and bake for half an hour. Serve with crème fraîche."
    );
}

#[test]
fn a_snippet_is_cut_around_the_best_stretch() {
    // Two hundred words, "apple" at 20, and "apple pie" at 120 and 121.
    let mut text: Vec<String> = (0..200).map(|i| format!("n{i}")).collect();
    text[20] = "apple".into();
    text[120] = "apple".into();
    text[121] = "pie".into();
    let index = Index::build(vec![page("/", "", &text.join("\n"))]);
    let snippet = index.search("apple pie", 1).hits[0].snippet.clone();
    let part = |text: &str, hit| Part {
        text: text.into(),
        hit,
    };
    let after: Vec<String> = (122..145).map(|i| format!("n{i}")).collect();
    assert_eq!(
        snippet,
        [
            part("… n115 n116 n117 n118 n119 ", false),
            part("apple", true),
            part(" ", false),
            part("pie", true),
            part(&format!(" {} …", after.join(" ")), false),
        ]
    );
}

#[test]
fn a_page_found_by_its_title_shows_its_start() {
    let index = Index::build(vec![
        page("/", "Contact", "  Write to us.  "),
        page("/e", "Empty", ""),
    ]);
    let snippet = |query| index.search(query, 1).hits[0].snippet.clone();
    assert_eq!(
        snippet("contact"),
        [Part {
            text: "Write to us.".into(),
            hit: false
        }]
    );
    assert!(snippet("empty").is_empty());
}

#[test]
fn the_file_gives_the_index_back() {
    for index in [index(), Index::build(Vec::new())] {
        let bytes = index.to_bytes();
        assert_eq!(Index::from_bytes(&bytes).unwrap(), index);
        assert_eq!(Index::build(index.pages().to_vec()).to_bytes(), bytes);
    }
}

#[test]
fn large_numbers_survive_the_file() {
    // Lengths and gaps of one, two and three bytes.
    let mut pages: Vec<Page> = (0..20_000).map(|_| page("", "", "")).collect();
    for at in [0, 127, 128, 19_999] {
        pages[at].text = "word ".repeat(at + 1);
    }
    let index = Index::build(pages);
    assert_eq!(Index::from_bytes(&index.to_bytes()).unwrap(), index);
}

#[test]
fn a_file_that_is_not_an_index_is_refused() {
    assert_eq!(Index::from_bytes(b""), Err(Error::NotAnIndex));
    assert_eq!(
        Index::from_bytes(b"<!doctype html>"),
        Err(Error::NotAnIndex)
    );
    let mut bytes = index().to_bytes();
    bytes[11] = 9;
    assert_eq!(Index::from_bytes(&bytes), Err(Error::Version(9)));
}

#[test]
fn a_damaged_file_never_crashes() {
    let bytes = index().to_bytes();
    // Cut anywhere, it is refused.
    for end in 0..bytes.len() {
        assert!(Index::from_bytes(&bytes[..end]).is_err(), "cut at {end}");
    }
    assert_eq!(
        Index::from_bytes(&[&bytes[..], &[0]].concat()),
        Err(Error::Damaged("it goes on after its end"))
    );
    // With any byte changed, it is refused or it is some other index that can be searched.
    for at in 12..bytes.len() {
        for change in [0x01, 0x80, 0xff] {
            let mut bytes = bytes.clone();
            bytes[at] ^= change;
            if let Ok(index) = Index::from_bytes(&bytes) {
                index.search("bake bread lentl", 10);
            }
        }
    }
}

#[test]
fn false_numbers_are_refused() {
    let read = |rest: &[u8]| Index::from_bytes(&[&b"searchworks\x01"[..], rest].concat());
    // Four billion pages, and none there.
    assert_eq!(
        read(&[0xff, 0xff, 0xff, 0xff, 0x0f]),
        Err(Error::Damaged("it stops early"))
    );
    assert_eq!(
        read(&[0xff, 0xff, 0xff, 0xff, 0x1f]),
        Err(Error::Damaged("a number is too large"))
    );
    // One empty page and the word "a", on page 0 once in the text; then the same with something wrong.
    assert!(read(&[1, 0, 0, 0, 1, 0, 1, b'a', 1, 0, 0, 1]).is_ok());
    assert_eq!(
        read(&[1, 0, 0, 0, 1, 0, 1, b'a', 1, 1, 0, 1]),
        Err(Error::Damaged("a word is on a page that isn't there"))
    );
    assert_eq!(
        read(&[1, 0, 0, 0, 1, 0, 1, b'a', 1, 0, 0, 0]),
        Err(Error::Damaged("a word is on a page no times"))
    );
    assert_eq!(
        read(&[1, 0, 0, 0, 1, 1, 1, b'a', 1, 0, 0, 1]),
        Err(Error::Damaged("a word shares more than the one before has"))
    );
    assert_eq!(
        read(&[1, 0, 0, 0, 1, 0, 0, 1, 0, 0, 1]),
        Err(Error::Damaged("its words are out of order"))
    );
    assert_eq!(
        read(&[1, 1, 0xff, 0, 0, 0]),
        Err(Error::Damaged("its text is not UTF-8"))
    );
}
