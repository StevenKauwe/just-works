//! `jw notices`: the license texts that travel with what we ship. Which crates go into a page or a command line is
//! what `cargo tree` says is compiled into it (no dev-, build- or proc-macro dependencies), and each crate's texts are
//! the license and notice files its package holds. A crate with none needs a reviewed text in notices/notices.toml:
//! a text is never made up from the license's name. Which licenses are allowed is deny.toml's business (`just deps`).

use crate::Result;
use crate::tools::{self, Tool};
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write;
use std::path::{Path, PathBuf};
use std::process::Command;

/// The folder of reviewed texts, and the file in it that says which crates each is for.
const FOLDER: &str = "notices";
const CONFIG: &str = "notices.toml";

/// The file beside each published page.
pub const PAGE_FILE: &str = "THIRD_PARTY_NOTICES.txt";

const WASM: &str = "wasm32-unknown-unknown";

/// A package by name and version.
type Id = (String, String);

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct Config {
    #[serde(default)]
    text: Vec<Reviewed>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Reviewed {
    file: String,
    crates: Vec<String>,
}

impl Config {
    fn read(root: &Path) -> Result<Config> {
        let path = root.join(FOLDER).join(CONFIG);
        match std::fs::read_to_string(&path) {
            Ok(text) => toml::from_str(&text).map_err(|e| format!("{}: {e}", path.display())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Config::default()),
            Err(e) => Err(format!("{}: {e}", path.display())),
        }
    }

    fn file_for(&self, name: &str) -> Option<&str> {
        self.text
            .iter()
            .find(|t| t.crates.iter().any(|c| c == name))
            .map(|t| t.file.as_str())
    }
}

#[derive(Deserialize)]
struct Metadata {
    packages: Vec<Package>,
    workspace_members: BTreeSet<String>,
}

#[derive(Deserialize)]
struct Package {
    id: String,
    name: String,
    version: String,
    license: Option<String>,
    license_file: Option<PathBuf>,
    source: Option<String>,
    repository: Option<String>,
    manifest_path: PathBuf,
}

/// Every package that is not the workspace's own.
fn third_party(root: &Path) -> Result<BTreeMap<Id, Package>> {
    let out = cargo(root, &["metadata", "--format-version", "1", "--locked"])?;
    let meta: Metadata = serde_json::from_str(&out).map_err(|e| format!("cargo metadata: {e}"))?;
    Ok(meta
        .packages
        .into_iter()
        .filter(|p| !meta.workspace_members.contains(&p.id))
        .map(|p| ((p.name.clone(), p.version.clone()), p))
        .collect())
}

fn cargo(root: &Path, args: &[&str]) -> Result<String> {
    let out = Command::new("cargo")
        .args(args)
        .current_dir(root)
        .output()
        .map_err(|e| format!("cargo {}: {e}", args[0]))?;
    if !out.status.success() {
        let why = String::from_utf8_lossy(&out.stderr);
        return Err(format!("cargo {}: {}", args[0], why.trim()));
    }
    String::from_utf8(out.stdout).map_err(|e| format!("cargo {}: {e}", args[0]))
}

/// What is compiled into something: these workspace packages, with these features, for this target.
struct Build {
    packages: Vec<String>,
    features: Vec<String>,
    target: String,
}

impl Build {
    /// Every package cargo compiles into it, the workspace's own among them.
    fn crates(&self, root: &Path) -> Result<BTreeSet<Id>> {
        let mut args = vec![
            "tree",
            "--locked",
            "--target",
            &self.target,
            "--edges",
            "normal,no-proc-macro",
            "--prefix",
            "none",
            "--format",
            "{p}",
        ];
        for p in &self.packages {
            args.extend(["--package", p]);
        }
        for f in &self.features {
            args.extend(["--features", f]);
        }
        // A line is `name vVERSION`, sometimes followed by where it is from.
        Ok(cargo(root, &args)?
            .lines()
            .filter_map(|line| {
                let mut words = line.split(' ');
                let name = words.next()?;
                let version = words.next()?.strip_prefix('v')?;
                Some((name.to_owned(), version.to_owned()))
            })
            .collect())
    }
}

/// The page of a tool: its WebAssembly crate (`<tool>-wasm`, unless tool.toml says otherwise).
fn page(tool: &Tool) -> Build {
    let wasm = tool.wasm.clone().unwrap_or_default();
    Build {
        packages: vec![
            wasm.package
                .unwrap_or_else(|| format!("{}-wasm", tool.name)),
        ],
        features: wasm.features,
        target: WASM.to_owned(),
    }
}

/// Where a crate is from, for the reader who wants its source.
fn source(p: &Package) -> String {
    if p.source.as_deref().is_some_and(|s| s.contains("crates.io")) {
        format!("https://crates.io/crates/{}/{}", p.name, p.version)
    } else {
        p.repository.clone().unwrap_or_default()
    }
}

/// The license and notice files a package holds, anywhere in it: code and data it carries from others keep theirs
/// further down. None when no file at its top (or in a license folder there, or named by its manifest) is a license:
/// a NOTICE, a COPYRIGHT or the license of one part of it does not give the crate's terms.
fn own_texts(p: &Package) -> Result<Option<Vec<(String, String)>>> {
    let top = p.manifest_path.parent().unwrap_or(&p.manifest_path);
    let starts = |name: &std::ffi::OsStr, with: &[&str]| {
        let name = name.to_string_lossy().to_ascii_lowercase();
        // Source files that are about licenses are not license texts.
        with.iter().any(|w| name.starts_with(w))
            && !name.ends_with(".rs")
            && !name.ends_with(".star")
    };
    let license = ["license", "licence", "copying", "unlicense"];
    let (mut files, mut terms) = (BTreeSet::new(), false);
    let mut folders = vec![top.to_path_buf()];
    while let Some(folder) = folders.pop() {
        let wrong = |e: std::io::Error| format!("{}: {e}", folder.display());
        let licenses = folder != top && folder.file_name().is_some_and(|n| starts(n, &license));
        for entry in std::fs::read_dir(&folder).map_err(wrong)? {
            let entry = entry.map_err(wrong)?;
            let name = entry.file_name();
            if entry.file_type().map_err(wrong)?.is_dir() {
                folders.push(entry.path());
            } else if licenses || starts(&name, &license) {
                terms |= folder == top || (licenses && folder.parent() == Some(top));
                files.insert(entry.path());
            } else if starts(&name, &["notice", "copyright"]) {
                files.insert(entry.path());
            }
        }
    }
    if let Some(file) = &p.license_file {
        files.insert(top.join(file));
        terms = true;
    }
    if !terms {
        return Ok(None);
    }
    files
        .into_iter()
        .map(|path| {
            let name = path.strip_prefix(top).unwrap_or(&path);
            Ok((name.to_string_lossy().into_owned(), read(&path)?))
        })
        .collect::<Result<_>>()
        .map(Some)
}

fn read(path: &Path) -> Result<String> {
    let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(String::from_utf8_lossy(&bytes)
        .replace("\r\n", "\n")
        .trim_end()
        .to_owned())
}

/// The notices for `crates`: what is used, then each text once with the crates it is for. Every crate with no text is
/// named in the error.
fn render(
    root: &Path,
    title: &str,
    config: &Config,
    packages: &BTreeMap<Id, Package>,
    crates: &BTreeSet<Id>,
) -> Result<String> {
    let mut list = String::new();
    // Each text, and what it is the text of.
    let mut texts: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut missing = Vec::new();
    for (id, p) in crates.iter().filter_map(|id| Some((id, packages.get(id)?))) {
        let (name, version) = id;
        let license = p.license.as_deref().unwrap_or("see its license file");
        let _ = writeln!(list, "{name} {version}  {license}  {}", source(p));
        if license.contains("MPL-2.0") {
            let _ = writeln!(
                list,
                "    Its files are under MPL-2.0 and used unmodified; their source: \
                 https://crates.io/api/v1/crates/{name}/{version}/download"
            );
        }
        let found = match own_texts(p)? {
            Some(found) => found,
            None => match config.file_for(name) {
                Some(file) => vec![(file.to_owned(), read(&root.join(FOLDER).join(file))?)],
                None => {
                    missing.push(format!("{name} {version} ({license}, {})", source(p)));
                    continue;
                }
            },
        };
        for (file, text) in found {
            texts
                .entry(text)
                .or_default()
                .push(format!("{name} {version} ({file})"));
        }
    }
    if !missing.is_empty() {
        return Err(format!(
            "no license text for:\n  {}\nAdd the text its authors publish to {FOLDER}/ and name it in {FOLDER}/{CONFIG}.",
            missing.join("\n  ")
        ));
    }
    let mut texts: Vec<_> = texts.into_iter().map(|(text, of)| (of, text)).collect();
    texts.sort();
    let rule = "=".repeat(100);
    let mut out = format!(
        "{title}\n\nThese third-party Rust crates are compiled into it. Their licenses and notices follow.\n\n{list}"
    );
    for (of, text) in texts {
        let _ = write!(out, "\n{rule}\n{}\n{rule}\n\n{text}\n", of.join("\n"));
    }
    Ok(out)
}

/// An entry that no shipped crate needs, or that names a file that is not there.
fn stale(config: &Config, packages: &BTreeMap<Id, Package>, crates: &BTreeSet<Id>) -> Result {
    let mut needed = BTreeSet::new();
    for p in crates.iter().filter_map(|id| packages.get(id)) {
        if own_texts(p)?.is_none() {
            needed.insert(p.name.as_str());
        }
    }
    let unused: Vec<&str> = config
        .text
        .iter()
        .flat_map(|t| &t.crates)
        .map(String::as_str)
        .filter(|name| !needed.contains(name))
        .collect();
    if unused.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "{FOLDER}/{CONFIG} has texts nothing needs (no longer shipped, or shipping its own): {}",
            unused.join(", ")
        ))
    }
}

/// The notices for a tool's page, or with `target` for its command line built for that target.
pub fn notices(root: &Path, tool: &str, target: Option<&str>) -> Result<String> {
    let tools = tools::load(root)?;
    let tool = tools
        .iter()
        .find(|t| t.name == tool)
        .ok_or_else(|| format!("no tool named {tool}"))?;
    let (build, what) = match target {
        None => (page(tool), format!("the {} page", tool.name)),
        Some(target) => (
            Build {
                packages: vec![format!("{}-cli", tool.name)],
                features: vec![],
                target: target.to_owned(),
            },
            format!("the {} command line ({target})", tool.name),
        ),
    };
    render(
        root,
        &format!("Third-party notices for {what}"),
        &Config::read(root)?,
        &third_party(root)?,
        &build.crates(root)?,
    )
}

/// The targets deny.toml says the tools are built for, without WebAssembly.
fn native_targets(root: &Path) -> Result<Vec<String>> {
    #[derive(Deserialize)]
    struct Deny {
        graph: Graph,
    }
    #[derive(Deserialize)]
    struct Graph {
        targets: Vec<String>,
    }
    let text =
        std::fs::read_to_string(root.join("deny.toml")).map_err(|e| format!("deny.toml: {e}"))?;
    let deny: Deny = toml::from_str(&text).map_err(|e| format!("deny.toml: {e}"))?;
    Ok(deny
        .graph
        .targets
        .into_iter()
        .filter(|t| t != WASM)
        .collect())
}

/// `jw notices --check`: every page and every command line has a text for each of its crates, and no reviewed entry is
/// left over.
pub fn check(root: &Path) -> Result {
    let tools = tools::load(root)?;
    let mut builds: Vec<Build> = tools.iter().map(page).collect();
    for target in native_targets(root)? {
        builds.push(Build {
            packages: tools.iter().map(|t| format!("{}-cli", t.name)).collect(),
            features: vec![],
            target,
        });
    }
    let mut crates = BTreeSet::new();
    for build in &builds {
        crates.extend(build.crates(root)?);
    }
    let config = Config::read(root)?;
    let packages = third_party(root)?;
    render(root, "", &config, &packages, &crates)?;
    stale(&config, &packages, &crates)?;
    let shipped = crates.iter().filter(|id| packages.contains_key(id)).count();
    println!("notices: a license text for each of the {shipped} third-party crates shipped");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A made-up workspace in a temporary folder: `app` uses one crate of each kind, all from paths outside it.
    struct Fixture(PathBuf);

    impl Fixture {
        /// `dep` is the crate that ends up in `app`; these are the files its package holds besides its source.
        fn new(name: &str, dep: &[(&str, &str)]) -> Fixture {
            let root =
                std::env::temp_dir().join(format!("jw-notices-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&root);
            let f = Fixture(root);
            f.write(
                "ws/Cargo.toml",
                "[workspace]\nmembers = [\"app\"]\nresolver = \"3\"\n",
            );
            f.write(
                "ws/app/Cargo.toml",
                "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\
                 [dependencies]\nshipped = { path = \"../../shipped\" }\nmacros = { path = \"../../macros\" }\n\
                 [dev-dependencies]\ntesting = { path = \"../../testing\" }\n\
                 [build-dependencies]\nbuilding = { path = \"../../building\" }\n",
            );
            f.write("ws/app/src/lib.rs", "");
            f.write("ws/app/build.rs", "fn main() {}");
            for (name, extra) in [
                ("shipped", ""),
                ("macros", "[lib]\nproc-macro = true\n"),
                ("testing", ""),
                ("building", ""),
            ] {
                f.write(
                    &format!("{name}/Cargo.toml"),
                    &format!(
                        "[package]\nname = \"{name}\"\nversion = \"1.0.0\"\nedition = \"2024\"\nlicense = \"MPL-2.0\"\n\
                         repository = \"https://example.com/{name}\"\n{extra}"
                    ),
                );
                f.write(&format!("{name}/src/lib.rs"), "");
            }
            for (file, text) in dep {
                f.write(&format!("shipped/{file}"), text);
            }
            cargo(&f.root(), &["generate-lockfile", "--offline"]).unwrap();
            f
        }

        fn root(&self) -> PathBuf {
            self.0.join("ws")
        }

        fn write(&self, path: &str, text: &str) {
            let path = self.0.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }

        fn crates(&self) -> BTreeSet<Id> {
            let build = Build {
                packages: vec!["app".into()],
                features: vec![],
                target: WASM.into(),
            };
            build.crates(&self.root()).unwrap()
        }

        fn render(&self) -> Result<String> {
            let root = self.root();
            render(
                &root,
                "title",
                &Config::read(&root)?,
                &third_party(&root)?,
                &self.crates(),
            )
        }

        fn stale(&self) -> Result {
            let root = self.root();
            stale(&Config::read(&root)?, &third_party(&root)?, &self.crates())
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn only_what_is_compiled_in_is_listed_with_its_own_texts() {
        let f = Fixture::new(
            "own",
            &[
                ("LICENSE-MIT", "Copyright (c) Some Author\r\n"),
                ("NOTICE", "a notice"),
                ("vendored/LICENSE", "of the code it carries"),
            ],
        );
        let out = f.render().unwrap();
        assert!(
            out.contains("shipped 1.0.0  MPL-2.0  https://example.com/shipped\n"),
            "{out}"
        );
        assert!(out.contains("Copyright (c) Some Author\n"), "{out}");
        assert!(out.contains("shipped 1.0.0 (NOTICE)"), "{out}");
        assert!(out.contains("shipped 1.0.0 (vendored/LICENSE)"), "{out}");
        assert!(
            out.contains("their source: https://crates.io/api/v1/crates/shipped/1.0.0/download"),
            "{out}"
        );
        for left_out in ["app ", "macros", "testing", "building"] {
            assert!(!out.contains(left_out), "{left_out} in {out}");
        }
    }

    #[test]
    fn a_crate_with_no_license_text_fails_by_name_until_one_is_reviewed() {
        // Neither a notice nor the license of one part of it is the crate's license.
        let f = Fixture::new(
            "none",
            &[("NOTICE", "a notice"), ("part/LICENSE", "a part's")],
        );
        let why = f.render().unwrap_err();
        assert!(why.contains("shipped 1.0.0 (MPL-2.0"), "{why}");

        f.write(
            "ws/notices/notices.toml",
            "[[text]]\nfile = \"LICENSE-shipped\"\ncrates = [\"shipped\"]\n",
        );
        let why = f.render().unwrap_err();
        assert!(why.contains("LICENSE-shipped"), "{why}");

        f.write("ws/notices/LICENSE-shipped", "the reviewed text");
        assert!(f.render().unwrap().contains("the reviewed text"));
        f.stale().unwrap();
    }

    #[test]
    fn a_reviewed_text_nothing_needs_is_refused() {
        let f = Fixture::new("stale", &[("LICENSE", "its own")]);
        f.write(
            "ws/notices/notices.toml",
            "[[text]]\nfile = \"LICENSE-x\"\ncrates = [\"shipped\", \"testing\"]\n",
        );
        let why = f.stale().unwrap_err();
        assert!(why.ends_with("shipped, testing"), "{why}");
    }
}
