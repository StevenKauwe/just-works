//! The pinned models (`models.lock.json`): downloaded once into the just-works store's cache of pinned downloads
//! (`cache/<sha256>`, see docs/store.md), checked by size and SHA-256, and bundled with the browser runtime for a
//! web application. The speech files of `speak.lock.json` share that cache.
use jw_store::Store;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

/// The pins this build was made with; `--manifest` reads another file instead.
const PINNED: &str = include_str!("../../../models.lock.json");

/// Where to get the models, for messages about a missing one.
pub const HOW_TO_GET: &str = "run `speechworks models install` to download the pinned models from huggingface.co, or pass --model FILE.gguf";

/// One pinned model.
pub struct Pin {
    pub id: String,
    pub sha256: String,
    pub bytes: u64,
    pub source: String,
}

impl Pin {
    /// Where the verified model lives in the store.
    pub fn file(&self, store: &Store) -> PathBuf {
        store.cache_path(&self.sha256)
    }
}

/// A model manifest: the pinned one, or the file given.
pub fn manifest(path: Option<&Path>) -> Result<Value, String> {
    let text = match path {
        Some(p) => fs::read_to_string(p).map_err(|e| format!("{}: {e}", p.display()))?,
        None => PINNED.to_string(),
    };
    let manifest: Value =
        serde_json::from_str(&text).map_err(|e| format!("model manifest: {e}"))?;
    if manifest["schema"] != 1 || manifest["sampleRate"] != 16000 {
        return Err("unsupported model manifest".into());
    }
    let models = manifest["models"]
        .as_object()
        .ok_or("models must be an object")?;
    for key in ["draft", "final"] {
        let id = manifest["defaults"][key]
            .as_str()
            .ok_or("missing default model")?;
        if !models.contains_key(id) {
            return Err(format!("default model {id} is not in the manifest"));
        }
    }
    pins(&manifest)?;
    Ok(manifest)
}

/// Every model of a manifest, its pins checked.
pub fn pins(manifest: &Value) -> Result<Vec<Pin>, String> {
    let models = manifest["models"]
        .as_object()
        .ok_or("models must be an object")?;
    models.iter().map(|(id, spec)| pin(id, spec)).collect()
}

/// One pinned file, `{"source", "sha256", "bytes"}`, checked.
pub fn pin(id: &str, spec: &Value) -> Result<Pin, String> {
    let sha256 = spec["sha256"]
        .as_str()
        .ok_or_else(|| format!("{id}: missing checksum"))?;
    let bytes = spec["bytes"]
        .as_u64()
        .ok_or_else(|| format!("{id}: missing size"))?;
    if sha256.len() != 64
        || !sha256
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        || bytes == 0
        || bytes > 512 * 1024 * 1024
    {
        return Err(format!("invalid checksum/size for {id}"));
    }
    let source = spec["source"]
        .as_str()
        .ok_or_else(|| format!("{id}: missing source"))?;
    if !source.starts_with("https://") || source.contains('\n') {
        return Err(format!("{id}: model downloads require HTTPS"));
    }
    Ok(Pin {
        id: id.into(),
        sha256: sha256.into(),
        bytes,
        source: source.into(),
    })
}

/// The manifest's default model for final text.
pub fn default_pin(manifest: &Value) -> Result<Pin, String> {
    let id = manifest["defaults"]["final"]
        .as_str()
        .ok_or("missing default model")?;
    pins(manifest)?
        .into_iter()
        .find(|p| p.id == id)
        .ok_or_else(|| format!("default model {id} is not in the manifest"))
}

fn digest(path: &Path) -> std::io::Result<(u64, String)> {
    let mut file = fs::File::open(path)?;
    let mut hash = Sha256::new();
    let mut count = 0;
    let mut bytes = vec![0u8; 1 << 16];
    loop {
        let n = file.read(&mut bytes)?;
        if n == 0 {
            break;
        }
        hash.update(&bytes[..n]);
        count += n as u64;
    }
    Ok((count, format!("{:x}", hash.finalize())))
}

fn verify(path: &Path, bytes: u64, hash: &str) -> Result<(), String> {
    let (actual, checksum) = digest(path).map_err(|e| format!("{}: {e}", path.display()))?;
    if actual != bytes || checksum != hash {
        return Err(format!(
            "{} does not match its pinned checksum/size",
            path.display()
        ));
    }
    Ok(())
}

/// What a folder holds of a pinned model.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Status {
    Ok,
    Missing,
    Mismatch,
}

impl Status {
    pub fn name(self) -> &'static str {
        match self {
            Status::Ok => "ok",
            Status::Missing => "missing",
            Status::Mismatch => "mismatch",
        }
    }
}

pub fn status(store: &Store, pin: &Pin) -> Status {
    let file = pin.file(store);
    if !file.is_file() {
        Status::Missing
    } else if verify(&file, pin.bytes, &pin.sha256).is_ok() {
        Status::Ok
    } else {
        Status::Mismatch
    }
}

/// The verified model in the store: there already, or downloaded now. Returns its path.
pub fn install(store: &Store, pin: &Pin) -> Result<PathBuf, String> {
    store.fetch_pinned(&pin.source, pin.bytes, &pin.sha256)
}

/// The browser runtime files `scripts/build-web.sh` puts in pkg/, all of which a bundle needs.
const RUNTIME: [&str; 14] = [
    "worker.js",
    "worker-entry.js",
    "speechworks.js",
    "pool-owner.js",
    "runtime-loader.js",
    "runtime-config.js",
    "model-cache.js",
    "model-source.js",
    "transcript.js",
    "capture-worklet.js",
    "speechworks_web.js",
    "speechworks_web_bg.wasm",
    "relaxed/speechworks_web.js",
    "relaxed/speechworks_web_bg.wasm",
];

/// Install the browser runtime in `pkg` and every model of the manifest into `dest`, as one directory a web
/// application serves: the models content-addressed (and split into parts of at most `part_bytes`, if given),
/// and a `models.json` that names them by same-origin URL. `dest` is replaced whole, or left as it was.
pub fn bundle(
    pkg: &Path,
    dest: &Path,
    store: &Store,
    mut manifest: Value,
    part_bytes: Option<u64>,
) -> Result<(), String> {
    if let Some(bytes) = part_bytes
        && !(1024 * 1024..=512 * 1024 * 1024).contains(&bytes)
    {
        return Err("model part size must be between 1 and 512 MiB".into());
    }
    for file in RUNTIME {
        if !pkg.join(file).is_file() {
            return Err(format!(
                "missing built artifact {file} in {}; run scripts/build-web.sh",
                pkg.display()
            ));
        }
    }
    let io = |e: std::io::Error| e.to_string();
    let parent = dest
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    fs::create_dir_all(parent).map_err(io)?;
    validate_destination(&[pkg, store.root()], pkg, dest)?;
    let stage = parent.join(format!(".speechworks-stage-{}", std::process::id()));
    if stage.exists() {
        return Err("staging directory already exists".into());
    }
    fs::create_dir(&stage).map_err(io)?;
    let result = (|| -> Result<(), String> {
        copy_dir(pkg, &stage).map_err(io)?;
        fs::create_dir_all(stage.join("models")).map_err(io)?;
        for pin in pins(&manifest)? {
            let file = install(store, &pin)?;
            let spec = &mut manifest["models"][&pin.id];
            stage_model(&file, &stage, spec, part_bytes)?;
            // Download locations can include deployment-only signed URLs. The browser only needs the verified
            // same-origin URL.
            spec.as_object_mut()
                .ok_or("model must be an object")?
                .remove("source");
        }
        fs::write(
            stage.join("models.json"),
            serde_json::to_vec_pretty(&manifest).map_err(|e| e.to_string())?,
        )
        .map_err(io)?;
        let backup = parent.join(format!(".speechworks-previous-{}", std::process::id()));
        if backup.exists() {
            return Err("backup destination already exists".into());
        }
        let previous = dest.exists();
        if previous {
            fs::rename(dest, &backup).map_err(io)?;
        }
        if let Err(error) = fs::rename(&stage, dest) {
            if previous {
                fs::rename(&backup, dest).map_err(io)?;
            }
            return Err(error.to_string());
        }
        if previous {
            fs::remove_dir_all(backup).map_err(io)?;
        }
        Ok(())
    })();
    if stage.exists() {
        let _ = fs::remove_dir_all(&stage);
    }
    result
}

fn copy_dir(source: &Path, dest: &Path) -> std::io::Result<()> {
    fs::create_dir_all(dest)?;
    for entry in fs::read_dir(source)? {
        let entry = entry?;
        let to = dest.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_dir(&entry.path(), &to)?;
        } else {
            fs::copy(entry.path(), to)?;
        }
    }
    Ok(())
}

/// `dest` is replaced whole, so it must not hold any of `sources` (nor be one), nor lie inside `inside`.
fn validate_destination(sources: &[&Path], inside: &Path, dest: &Path) -> Result<(), String> {
    let canonical = |p: &Path| fs::canonicalize(p).map_err(|e| format!("{}: {e}", p.display()));
    let resolved = if dest.exists() {
        canonical(dest)?
    } else {
        let parent = dest
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        canonical(parent)?.join(dest.file_name().ok_or("destination needs a name")?)
    };
    for source in sources {
        if source.exists() && canonical(source)?.starts_with(&resolved) {
            return Err(format!(
                "destination {} would replace {}",
                dest.display(),
                source.display()
            ));
        }
    }
    if resolved.starts_with(canonical(inside)?) {
        return Err(format!(
            "destination must not be inside {}",
            inside.display()
        ));
    }
    Ok(())
}

/// Copy a verified model into the bundle's models/, whole or in parts, and point its manifest entry at it.
fn stage_model(
    file: &Path,
    stage: &Path,
    spec: &mut Value,
    part_bytes: Option<u64>,
) -> Result<(), String> {
    let hash = spec["sha256"].as_str().ok_or("missing model checksum")?;
    let bytes = spec["bytes"].as_u64().ok_or("missing model size")?;
    let name = format!("{hash}.gguf");
    let relative = format!("models/{name}");
    let object = spec.as_object_mut().ok_or("model must be an object")?;
    object.remove("parts");
    object.insert("url".into(), Value::String(relative.clone()));
    let io = |e: std::io::Error| e.to_string();
    if let Some(limit) = part_bytes.filter(|&limit| bytes > limit) {
        if limit == 0 {
            return Err("model part size must be positive".into());
        }
        let mut input = fs::File::open(file).map_err(io)?;
        let mut remaining = bytes;
        let mut parts = Vec::new();
        while remaining > 0 {
            let count = remaining.min(limit);
            let part = format!("{name}.part-{:03}", parts.len());
            let mut output = fs::File::create(stage.join("models").join(&part)).map_err(io)?;
            if std::io::copy(&mut (&mut input).take(count), &mut output).map_err(io)? != count {
                return Err("model changed while being installed".into());
            }
            output.flush().map_err(io)?;
            parts.push(serde_json::json!({"url": part, "bytes": count}));
            remaining -= count;
        }
        object.insert("parts".into(), Value::Array(parts));
    } else {
        fs::copy(file, stage.join(relative)).map_err(io)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(what: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("speechworks-cli-{what}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn the_pinned_manifest_is_valid_and_names_its_default() {
        let m = manifest(None).unwrap();
        let pin = default_pin(&m).unwrap();
        assert_eq!(pin.id, m["defaults"]["final"]);
        assert!(
            pin.file(&Store::at(Path::new("home")))
                .ends_with(format!("cache/{}", pin.sha256))
        );
        assert_eq!(
            pins(&m).unwrap().len(),
            m["models"].as_object().unwrap().len()
        );
    }

    #[test]
    fn rejects_a_manifest_with_bad_pins() {
        let dir = scratch("manifest");
        let mut m: Value = serde_json::from_str(PINNED).unwrap();
        m["models"]["tiny"]["source"] = "http://example.com/tiny.gguf".into();
        fs::write(dir.join("m.json"), m.to_string()).unwrap();
        assert!(
            manifest(Some(&dir.join("m.json")))
                .unwrap_err()
                .contains("HTTPS")
        );
        m["models"]["tiny"]["sha256"] = "abc".into();
        fs::write(dir.join("m.json"), m.to_string()).unwrap();
        assert!(
            manifest(Some(&dir.join("m.json")))
                .unwrap_err()
                .contains("checksum")
        );
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn install_takes_a_verified_model_in_the_store_and_status_checks_it() {
        let store = Store::at(&scratch("install"));
        let pin = Pin {
            id: "t".into(),
            sha256: "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad".into(),
            bytes: 3,
            source: "https://example.invalid/x/abc.gguf".into(),
        };
        assert_eq!(status(&store, &pin), Status::Missing);
        fs::create_dir_all(pin.file(&store).parent().unwrap()).unwrap();
        fs::write(pin.file(&store), b"abc").unwrap();
        assert_eq!(status(&store, &pin), Status::Ok);
        assert_eq!(install(&store, &pin).unwrap(), pin.file(&store));
        fs::write(pin.file(&store), b"abd").unwrap();
        assert_eq!(status(&store, &pin), Status::Mismatch);
        fs::remove_dir_all(store.root()).unwrap();
    }

    #[test]
    fn model_parts_roundtrip_without_oversized_files_or_stale_manifest_parts() {
        let root = scratch("parts");
        fs::create_dir_all(root.join("models")).unwrap();
        let file = root.join("input");
        fs::write(&file, b"abcdefghijk").unwrap();
        let (_, hash) = digest(&file).unwrap();
        let mut spec = serde_json::json!({"sha256": hash, "bytes": 11});
        stage_model(&file, &root, &mut spec, Some(4)).unwrap();
        assert!(!root.join(spec["url"].as_str().unwrap()).exists());
        let mut joined = Vec::new();
        let parts = spec["parts"].as_array().unwrap();
        assert_eq!(parts.len(), 3);
        for part in parts {
            let bytes = fs::read(root.join("models").join(part["url"].as_str().unwrap())).unwrap();
            assert_eq!(bytes.len() as u64, part["bytes"].as_u64().unwrap());
            assert!(bytes.len() <= 4);
            joined.extend(bytes);
        }
        assert_eq!(joined, b"abcdefghijk");
        for limit in [Some(11), Some(20), None] {
            stage_model(&file, &root, &mut spec, limit).unwrap();
            assert!(spec.get("parts").is_none());
            verify(&root.join(spec["url"].as_str().unwrap()), 11, &hash).unwrap();
        }
        assert!(stage_model(&file, &root, &mut spec, Some(0)).is_err());
        fs::write(&file, b"short").unwrap();
        assert!(stage_model(&file, &root, &mut spec, Some(4)).is_err());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn rejects_wrong_hash_and_wrong_size() {
        let dir = scratch("checksum");
        let path = dir.join("f");
        fs::write(&path, b"abc").unwrap();
        let good = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        assert!(verify(&path, 3, good).is_ok());
        assert!(verify(&path, 4, good).is_err());
        assert!(verify(&path, 3, &"0".repeat(64)).is_err());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn rejects_recursive_or_destructive_install_destinations() {
        let root = scratch("destination");
        let (pkg, models) = (root.join("pkg"), root.join("models"));
        fs::create_dir_all(&pkg).unwrap();
        fs::create_dir_all(&models).unwrap();
        let check = |dest: &Path| validate_destination(&[&pkg, &models], &pkg, dest);
        let store = Store::at(&models);
        assert!(check(&root).is_err());
        assert!(check(&pkg).is_err());
        assert!(check(&models).is_err());
        assert!(check(&pkg.join("runtime")).is_err());
        assert!(check(root.parent().unwrap()).is_err());
        assert!(check(&root.join("installed")).is_ok());
        assert!(
            bundle(
                &pkg,
                &root.join("installed"),
                &store,
                manifest(None).unwrap(),
                None
            )
            .unwrap_err()
            .contains("missing built artifact")
        );
        fs::remove_dir_all(root).unwrap();
    }
}
