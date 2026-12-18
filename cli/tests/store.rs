//! `jw store` on a scratch store: settings, the space it holds, listing and collecting.
use std::path::PathBuf;
use std::process::Command;

fn jw(home: &PathBuf, args: &[&str]) -> String {
    let out = Command::new(env!("CARGO_BIN_EXE_jw"))
        .args(args)
        .env("JUST_WORKS_HOME", home)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap()
}

#[test]
fn config_du_list_and_gc() {
    let home = std::env::temp_dir().join(format!("jw-store-cli-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    assert!(jw(&home, &["store", "config"]).contains("budget = \"20GB\""));
    assert!(jw(&home, &["store", "config", "budget", "50GB"]).contains("budget = \"50GB\""));
    assert!(
        std::fs::read_to_string(home.join("config.toml"))
            .unwrap()
            .contains("50GB")
    );
    let store = jw_store::Store::at(&home);
    let opts = jw_store::Options {
        ttl: Some(std::time::Duration::ZERO),
        ..Default::default()
    };
    let spec = jw_store::Spec::new("demo.thing", "1", serde_json::json!({}));
    let id = store
        .put(spec, &opts, |d| {
            std::fs::write(d.join("x"), b"12345").map_err(|e| e.to_string())
        })
        .unwrap()
        .artifact
        .meta
        .id;
    let du: serde_json::Value =
        serde_json::from_str(&jw(&home, &["store", "du", "--json"])).unwrap();
    assert_eq!(
        (du["artifacts"].as_u64(), du["budget"].as_u64()),
        (Some(5), Some(50_000_000_000))
    );
    assert_eq!(du["kinds"]["demo.thing"], 5);
    assert!(jw(&home, &["store", "list", "--tool", "demo"]).contains(&id));
    assert_eq!(
        jw(&home, &["store", "list", "--tool", "other", "--json"]).trim(),
        "[]"
    );
    let gc: serde_json::Value =
        serde_json::from_str(&jw(&home, &["store", "gc", "--json"])).unwrap();
    assert_eq!(gc["removed"][0], id.as_str());
    std::fs::remove_dir_all(&home).unwrap();
}
