//! `jw settings` (cli/src/settings.rs), on the repository's own declarations and made-up answers from GitHub.

use super::{Scene, said};
use serde_json::{Value, json};

const RULESET: &str = include_str!("../../../.github/rulesets/main.json");
const REPOSITORY: &str = include_str!("../../../.github/repository.json");
const PAGES: &str = include_str!("../../../.github/pages.json");
const LIST: &str = "rulesets?includes_parents=false&per_page=100";

fn scene(name: &str) -> Scene {
    let s = Scene::new(name);
    std::fs::create_dir_all(s.repo.join(".github/rulesets")).unwrap();
    std::fs::write(s.repo.join(".github/rulesets/main.json"), RULESET).unwrap();
    std::fs::write(s.repo.join(".github/repository.json"), REPOSITORY).unwrap();
    std::fs::write(s.repo.join(".github/pages.json"), PAGES).unwrap();
    s
}

/// `just settings --apply`, with no time between its reads.
fn apply(s: &Scene) -> std::process::Output {
    let mut run = s.jw(&super::with_stubs(), &["settings", "--apply"]);
    run.env("JW_SETTINGS_PAUSE", "0").output().unwrap()
}

/// The declared ruleset as GitHub gives it back: with what it adds, in its own order.
fn live_ruleset() -> Value {
    let mut live: Value = serde_json::from_str(RULESET).unwrap();
    live["id"] = json!(5);
    live["source_type"] = json!("Repository");
    live["rules"].as_array_mut().unwrap().reverse();
    live
}

fn live_repository(status: &str) -> Value {
    json!({ "name": "things", "has_wiki": true, "security_and_analysis": {
        "secret_scanning": { "status": status },
        "secret_scanning_push_protection": { "status": status },
        "dependabot_security_updates": { "status": "disabled" },
    } })
}

fn github(s: &Scene, ruleset: Option<&Value>, repository: &Value) {
    let list = match ruleset {
        // Someone else's ruleset is never ours to read or write.
        Some(_) => r#"[{"id":9,"name":"other"},{"id":5,"name":"main"}]"#,
        None => r#"[{"id":9,"name":"other"}]"#,
    };
    s.answer("GET", LIST, list);
    if let Some(ruleset) = ruleset {
        s.answer("GET", "rulesets/5", &ruleset.to_string());
    }
    // The repository itself has no path after its name.
    let file = s.gh.join("GET_repos_someone_things");
    std::fs::write(file, repository.to_string()).unwrap();
    // What GitHub adds beside what we declare is not ours.
    s.answer("GET", "pages", r#"{"build_type":"workflow","status":null}"#);
}

fn writes(s: &Scene) -> Vec<String> {
    let calls = s.calls();
    let written = calls.lines().filter(|c| !c.starts_with("api -X GET "));
    written.map(str::to_owned).collect()
}

/// It fails saying each of these, having changed nothing.
#[track_caller]
fn differs(s: &Scene, parts: &[&str]) {
    let out = s.run(&["settings"]);
    let text = said(&out);
    assert!(!out.status.success(), "{text}");
    for part in parts {
        assert!(text.contains(part), "{part:?} not in {text}");
    }
    assert!(writes(s).is_empty(), "{}", s.calls());
}

#[test]
fn settings_as_declared_pass_and_nothing_is_written_even_when_asked() {
    let s = scene("settings-same");
    github(&s, Some(&live_ruleset()), &live_repository("enabled"));
    for out in [s.run(&["settings"]), apply(&s)] {
        assert!(out.status.success(), "{}", said(&out));
        assert!(said(&out).contains("as declared"), "{}", said(&out));
    }
    assert!(writes(&s).is_empty(), "{}", s.calls());
    assert!(!s.calls().contains("rulesets/9"), "{}", s.calls());
}

#[test]
fn every_difference_is_named() {
    let s = scene("settings-differ");
    github(&s, None, &live_repository("disabled"));
    differs(
        &s,
        &[
            "ruleset main: GitHub has none",
            "secret_scanning.status: declared \"enabled\", live \"disabled\"",
            "secret_scanning_push_protection.status",
        ],
    );

    let mut live = live_ruleset();
    live["enforcement"] = json!("disabled");
    live["bypass_actors"] = json!([{ "actor_id": 5, "actor_type": "RepositoryRole" }]);
    live["rules"] = json!([
        { "type": "pull_request" },
        { "type": "deletion" },
        { "type": "required_status_checks", "parameters": {
            "strict_required_status_checks_policy": false,
            "required_status_checks": [{ "context": "ci/local", "integration_id": 1 }, { "context": "more" }],
        } },
    ]);
    github(&s, Some(&live), &live_repository("enabled"));
    differs(
        &s,
        &[
            "enforcement: declared \"active\", live \"disabled\"",
            "bypass_actors: declared []",
            "rules[non_fast_forward]: declared, not on GitHub",
            "rules[pull_request]: on GitHub, not declared",
            "strict_required_status_checks_policy: declared true, live false",
            "integration_id: not declared, live 1",
            "required_status_checks[more]: on GitHub, not declared",
        ],
    );
}

#[test]
fn what_github_does_not_show_is_unknown_not_fine() {
    let s = scene("settings-unknown");
    let mut live = live_ruleset();
    live.as_object_mut().unwrap().remove("bypass_actors");
    github(&s, Some(&live), &json!({ "name": "things" }));
    differs(
        &s,
        &[
            "unknown: ruleset main: bypass_actors",
            "unknown: security_and_analysis",
        ],
    );
    // A call that fails is no answer either.
    std::fs::remove_file(s.gh.join("GET_repos_someone_things")).unwrap();
    differs(&s, &["HTTP 404"]);
}

#[test]
fn apply_writes_the_declarations_and_looks_again() {
    for (name, existing, method) in [
        (
            "settings-create",
            None,
            "POST repos/someone/things/rulesets ",
        ),
        (
            "settings-update",
            Some("evaluate"),
            "PUT repos/someone/things/rulesets/5 ",
        ),
    ] {
        let s = scene(name);
        let live = existing.map(|enforcement| {
            let mut live = live_ruleset();
            live["enforcement"] = json!(enforcement);
            live
        });
        github(&s, live.as_ref(), &live_repository("disabled"));
        s.answer("POST", "rulesets", "{}");
        s.answer("PUT", "rulesets/5", "{}");
        std::fs::write(s.gh.join("PATCH_repos_someone_things"), "{}").unwrap();

        // GitHub takes it and still says otherwise: that is a failure.
        let out = apply(&s);
        assert!(!out.status.success(), "{}", said(&out));
        assert!(
            said(&out).contains("still, after applying"),
            "{}",
            said(&out)
        );
        let written = writes(&s);
        assert_eq!(written.len(), 2, "{written:?}");
        assert!(written[0].contains(method), "{written:?}");
        assert!(
            written[1].contains("PATCH repos/someone/things "),
            "{written:?}"
        );
        let bodies = std::fs::read_to_string(s.gh.join("bodies")).unwrap();
        let sent: Vec<Value> = bodies
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        let declared = [RULESET, REPOSITORY].map(|d| serde_json::from_str::<Value>(d).unwrap());
        assert_eq!(sent, declared);

        // Then as a GitHub that shows what it took.
        let after = s.gh.join("after");
        std::fs::create_dir_all(&after).unwrap();
        std::fs::write(
            after.join("GET_repos_someone_things_rulesets_includes_parents_false_per_page_100"),
            r#"[{"id":5,"name":"main"}]"#,
        )
        .unwrap();
        std::fs::write(
            after.join("GET_repos_someone_things_rulesets_5"),
            live_ruleset().to_string(),
        )
        .unwrap();
        std::fs::write(
            after.join("GET_repos_someone_things"),
            live_repository("enabled").to_string(),
        )
        .unwrap();
        let out = apply(&s);
        assert!(out.status.success(), "{}", said(&out));
    }
}

#[test]
fn a_pages_site_is_made_or_changed_as_declared() {
    for (name, live, method) in [
        ("settings-no-site", None, "POST"),
        (
            "settings-branch-site",
            Some(r#"{"build_type":"legacy"}"#),
            "PUT",
        ),
    ] {
        let s = scene(name);
        github(&s, Some(&live_ruleset()), &live_repository("enabled"));
        let site = s.gh.join("GET_repos_someone_things_pages");
        let said_first = match live {
            Some(live) => {
                std::fs::write(&site, live).unwrap();
                "pages: build_type: declared \"workflow\", live \"legacy\""
            }
            None => {
                std::fs::remove_file(&site).unwrap();
                "pages: GitHub has no Pages site"
            }
        };
        differs(&s, &[said_first]);
        // Making one is answered with the site, changing one with nothing.
        s.answer("POST", "pages", "{}");
        s.answer("PUT", "pages", "");
        let after = s.gh.join("after");
        std::fs::create_dir_all(&after).unwrap();
        std::fs::write(after.join("GET_repos_someone_things_pages"), PAGES).unwrap();
        let out = apply(&s);
        assert!(out.status.success(), "{}", said(&out));
        let written = writes(&s);
        let call = format!("{method} repos/someone/things/pages ");
        assert!(
            written.len() == 1 && written[0].contains(&call),
            "{written:?}"
        );
    }
}

#[test]
fn security_settings_github_is_slow_to_show_are_read_again() {
    // Shown as before once after the write, then as written.
    let s = scene("settings-slow");
    github(&s, Some(&live_ruleset()), &live_repository("disabled"));
    std::fs::write(s.gh.join("PATCH_repos_someone_things"), "{}").unwrap();
    let after = s.gh.join("after");
    std::fs::create_dir_all(&after).unwrap();
    let repository = "GET_repos_someone_things";
    let old = live_repository("disabled").to_string();
    std::fs::write(after.join(format!("{repository}.once")), &old).unwrap();
    std::fs::write(
        after.join(repository),
        live_repository("enabled").to_string(),
    )
    .unwrap();
    let out = apply(&s);
    assert!(out.status.success(), "{}", said(&out));
    assert!(said(&out).contains("(1 of 12)"), "{}", said(&out));
    assert!(!said(&out).contains("(2 of 12)"), "{}", said(&out));

    // Never shown as written: it gives up, having written once.
    std::fs::remove_dir_all(&after).unwrap();
    std::fs::write(s.gh.join(repository), &old).unwrap();
    std::fs::remove_file(s.gh.join("calls")).unwrap();
    let out = apply(&s);
    assert!(!out.status.success(), "{}", said(&out));
    for part in ["(12 of 12)", "still, after applying"] {
        assert!(said(&out).contains(part), "{part:?} not in {}", said(&out));
    }
    assert_eq!(writes(&s).len(), 1, "{}", s.calls());
}
