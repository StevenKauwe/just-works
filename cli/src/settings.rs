//! The repository's GitHub settings as code. `.github/rulesets/main.json` is a ruleset as GitHub's REST API takes it (and
//! its settings page imports), `.github/repository.json` the body of an "update a repository" call,
//! `.github/pages.json` that of creating or updating its Pages site. `jw settings` says where GitHub differs from them;
//! only `--apply` changes anything, and only what they declare.

use crate::Result;
use crate::gate::{api, send};
use serde_json::Value;
use std::time::Duration;

const RULESET: &str = ".github/rulesets/main.json";
const REPOSITORY: &str = ".github/repository.json";
const PAGES: &str = ".github/pages.json";

/// GitHub goes on showing the old security settings for a minute or two after taking new ones: how often they are read
/// again, and the seconds between, which the tests set to none.
const READS: u32 = 12;
const PAUSE: &str = "JW_SETTINGS_PAUSE";
const SECONDS: u64 = 15;

/// Say how GitHub differs from the declared settings, failing if it does or can't be told; with `apply`, set them first.
pub fn settings(apply: bool) -> Result {
    let ruleset = declared(RULESET)?;
    let repository = declared(REPOSITORY)?;
    let pages = declared(PAGES)?;
    let look = || look(&ruleset, &repository, &pages);
    let mut found = look()?;
    if apply {
        if !found.ruleset.is_empty() {
            match found.id {
                Some(id) => send("PUT", &format!("rulesets/{id}"), &ruleset)?,
                None => send("POST", "rulesets", &ruleset)?,
            };
            println!("settings: wrote {RULESET}");
        }
        if !found.repository.is_empty() {
            send("PATCH", "", &repository)?;
            println!("settings: wrote {REPOSITORY}");
        }
        if !found.pages.is_empty() {
            send(if found.site { "PUT" } else { "POST" }, "pages", &pages)?;
            println!("settings: wrote {PAGES}");
        }
        // What GitHub took is what it says now, not what it was sent.
        let wrote_repository = !found.repository.is_empty();
        found = look()?;
        let pause = std::env::var(PAUSE).ok().and_then(|s| s.parse().ok());
        let pause = Duration::from_secs(pause.unwrap_or(SECONDS));
        for read in 1..=READS {
            if !(wrote_repository && found.only_security()) {
                break;
            }
            println!(
                "settings: GitHub still shows the old security settings; reading them again in {} s ({read} of {READS})",
                pause.as_secs()
            );
            std::thread::sleep(pause);
            found = look()?;
        }
    }
    let lines = [found.ruleset, found.repository, found.pages].concat();
    if lines.is_empty() {
        println!("settings: GitHub is as declared");
        return Ok(());
    }
    for line in &lines {
        println!("{line}");
    }
    let then = if apply {
        "still, after applying"
    } else {
        "`just settings --apply` sets what is declared (needs admin)"
    };
    Err(format!(
        "{} setting(s) differ or can't be read; {then}",
        lines.len()
    ))
}

fn declared(file: &str) -> Result<Value> {
    let text = std::fs::read_to_string(file).map_err(|e| format!("{file}: {e}"))?;
    serde_json::from_str(&text).map_err(|e| format!("{file}: {e}"))
}

/// Where GitHub is not as declared, one line each, and the id of our ruleset there.
struct Found {
    id: Option<u64>,
    ruleset: Vec<String>,
    repository: Vec<String>,
    /// Whether there is a Pages site to change, or one has to be made.
    site: bool,
    pages: Vec<String>,
}

impl Found {
    /// All that still differs is security settings GitHub shows, but not yet as declared.
    fn only_security(&self) -> bool {
        self.ruleset.is_empty()
            && self.pages.is_empty()
            && !self.repository.is_empty()
            && self
                .repository
                .iter()
                .all(|l| l.starts_with("differs: security_and_analysis."))
    }
}

fn look(ruleset: &Value, repository: &Value, pages: &Value) -> Result<Found> {
    let name = ruleset["name"]
        .as_str()
        .ok_or_else(|| format!("{RULESET} has no name"))?;
    // Only the repository's own: one an organization sets is not ours to write.
    let all = api("GET", "rulesets?includes_parents=false&per_page=100", &[])?;
    let all = all.as_array().ok_or("GitHub's answer lists no rulesets")?;
    let id = match all.iter().find(|r| r["name"] == name) {
        Some(ours) => Some(ours["id"].as_u64().ok_or("GitHub's answer has no id")?),
        None => None,
    };
    let mut found = Found {
        id,
        ruleset: Vec::new(),
        repository: Vec::new(),
        site: true,
        pages: Vec::new(),
    };
    match id {
        None => found.ruleset.push(format!(
            "differs: ruleset {name}: GitHub has none by this name"
        )),
        Some(id) => {
            let live = api("GET", &format!("rulesets/{id}"), &[])?;
            // GitHub adds ids, dates and links beside what we declare; inside that, an addition is a change.
            for (key, want) in ruleset.as_object().into_iter().flatten() {
                let at = format!("ruleset {name}: {key}");
                member(&at, want, live.get(key), true, &mut found.ruleset);
            }
        }
    }
    let live = api("GET", "", &[])?;
    for (key, want) in repository.as_object().into_iter().flatten() {
        // The repository has many settings we say nothing about.
        member(key, want, live.get(key), false, &mut found.repository);
    }
    match api("GET", "pages", &[]) {
        Ok(live) => {
            for (key, want) in pages.as_object().into_iter().flatten() {
                let at = format!("pages: {key}");
                member(&at, want, live.get(key), false, &mut found.pages);
            }
        }
        // How GitHub says there is none.
        Err(why) if why.contains("HTTP 404") => {
            found.site = false;
            found
                .pages
                .push("differs: pages: GitHub has no Pages site".into());
        }
        Err(why) => return Err(why),
    }
    Ok(found)
}

/// Compare one declared property. GitHub leaves out what the reader may not see, so an absent one is unknown.
fn member(at: &str, want: &Value, live: Option<&Value>, whole: bool, out: &mut Vec<String>) {
    match live {
        None | Some(Value::Null) => out.push(format!(
            "unknown: {at}: GitHub doesn't say (reading it may need admin)"
        )),
        Some(live) => compare(at, want, live, whole, out),
    }
}

/// What a rule or a required check is known by.
fn known_by(item: &Value) -> Option<&str> {
    item.get("type").or_else(|| item.get("context"))?.as_str()
}

/// With `whole`, what GitHub has and we don't declare differs too, unless it is empty or off.
fn compare(at: &str, want: &Value, live: &Value, whole: bool, out: &mut Vec<String>) {
    match (want, live) {
        (Value::Object(want), Value::Object(live)) => {
            for (key, value) in want {
                member(&format!("{at}.{key}"), value, live.get(key), whole, out);
            }
            for (key, value) in live {
                let empty = matches!(value, Value::Null | Value::Bool(false))
                    || value.as_array().is_some_and(Vec::is_empty);
                if whole && !want.contains_key(key) && !empty {
                    out.push(format!("differs: {at}.{key}: not declared, live {value}"));
                }
            }
        }
        (Value::Array(want), Value::Array(live))
            if want.iter().chain(live).all(|i| known_by(i).is_some()) =>
        {
            // GitHub keeps no order in these.
            let named = |list: &[Value], name| list.iter().find(|i| known_by(i) == name).cloned();
            for item in want {
                let name = known_by(item);
                let at = format!("{at}[{}]", name.unwrap_or_default());
                match named(live, name) {
                    Some(other) => compare(&at, item, &other, whole, out),
                    None => out.push(format!("differs: {at}: declared, not on GitHub")),
                }
            }
            for item in live {
                let name = known_by(item);
                if named(want, name).is_none() {
                    let name = name.unwrap_or_default();
                    out.push(format!("differs: {at}[{name}]: on GitHub, not declared"));
                }
            }
        }
        _ if want != live => out.push(format!("differs: {at}: declared {want}, live {live}")),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::git;
    use serde_json::json;

    /// The declared ruleset has to keep holding what `jw merge` relies on, and not block how it moves main.
    #[test]
    fn the_declared_ruleset_is_the_merge_rule() {
        let root = git(&["rev-parse", "--show-toplevel"]).unwrap();
        let ruleset = declared(&format!("{root}/{RULESET}")).unwrap();
        assert_eq!(ruleset["enforcement"], "active");
        assert_eq!(ruleset["bypass_actors"], json!([]));
        assert_eq!(
            ruleset["conditions"]["ref_name"],
            json!({ "include": ["~DEFAULT_BRANCH"], "exclude": [] })
        );
        let rules = ruleset["rules"].as_array().unwrap();
        // No pull_request rule: several are merged by an ordinary push to main.
        let types: Vec<_> = rules.iter().filter_map(known_by).collect();
        assert_eq!(
            types,
            ["deletion", "non_fast_forward", "required_status_checks"]
        );
        let checks = &rules[2]["parameters"];
        assert_eq!(checks["strict_required_status_checks_policy"], true);
        // No integration_id: people's own `gh` posts the status.
        assert_eq!(
            checks["required_status_checks"],
            json!([{ "context": crate::gate::CONTEXT }])
        );
    }
}
