//! `ModelBuilder` (weights arriving in pieces) against `Model::load` (the file read by ranges).

use priorworks::model::{Load, Model, ModelBuilder};
use priorworks::store::{Bundle, BundleWriter, MemStore};
use std::sync::Arc;

/// The tiny test checkpoint as a weight file, at full or half size.
fn tiny(half: bool) -> Vec<u8> {
    let ckpt = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/tiny-clf.ckpt")).unwrap();
    priorworks::ckpt::bundle_bytes(ckpt, half).unwrap()
}

fn open(bytes: &[u8]) -> Bundle {
    Bundle::from_source(Box::new(Arc::new(bytes.to_vec()))).unwrap()
}

fn build(bytes: &[u8], piece: usize, how: Load) -> std::io::Result<Model> {
    let mut b = ModelBuilder::new(how);
    for p in bytes.chunks(piece) {
        b.push(p)?;
    }
    b.finish()
}

/// Every way of cutting `bytes` gives the model `Model::load` does.
fn same_as_loaded(bytes: &[u8]) {
    for how in [Load::Fit, Load::Predict] {
        let loaded = Model::load(&open(bytes), how).unwrap();
        for piece in [1, 7, 63, 4095, 65521, bytes.len()] {
            assert!(build(bytes, piece, how).unwrap() == loaded, "pieces of {piece} bytes, {how:?}");
        }
    }
}

#[test]
fn pieces_of_any_size_give_the_loaded_model() {
    same_as_loaded(&tiny(false));
    same_as_loaded(&tiny(true));
}

/// The real weights (mostly 16-bit tensors, which the tiny model may have none of), if they have been made.
#[test]
fn the_published_weights_in_pieces() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../models");
    let Ok(manifest) = std::fs::read_to_string(dir.join("classifier-v2-half.json")) else { return eprintln!("models/ not made, skipping") };
    let bytes = priorworks::store::join_parts(&manifest, |name| std::fs::read(dir.join(name))).unwrap();
    let loaded = Model::load(&open(&bytes), Load::Fit).unwrap();
    for piece in [4095, 1 << 20] {
        assert!(build(&bytes, piece, Load::Fit).unwrap() == loaded, "pieces of {piece} bytes");
    }
}

#[test]
fn a_file_that_stops_early_is_refused() {
    let bytes = tiny(false);
    let last = open(&bytes).entries.last().map(|e| (e.offset + e.nbytes) as usize).unwrap();
    for length in [0, 10, 100, bytes.len() / 2, last - 1] {
        let err = build(&bytes[..length], 4095, Load::Fit).err().expect("cut off");
        assert_eq!(err.kind(), std::io::ErrorKind::UnexpectedEof, "{length} bytes: {err}");
    }
    // (the padding after the last tensor is not needed)
    assert!(build(&bytes[..last], 4095, Load::Fit).is_ok());
}

#[test]
fn a_file_without_a_tensor_is_refused() {
    let whole = open(&tiny(false));
    let missing = "row_interactor.cls_tokens";
    let kept: Vec<_> = whole.entries.iter().filter(|e| e.name != missing).collect();
    assert_eq!(kept.len() + 1, whole.entries.len());
    let shapes: Vec<_> = kept.iter().map(|e| (e.name.as_str(), e.dtype.as_str(), e.dims.clone())).collect();
    let out = MemStore::new();
    let writer = BundleWriter::create_on(Box::new(out.clone()), &shapes).unwrap();
    for e in &kept {
        writer.write_bytes(&e.name, &whole.bytes(&e.name).unwrap()).unwrap();
    }
    let err = build(&out.bytes(), 4095, Load::Fit).err().expect("a tensor is missing");
    assert!(err.to_string().contains(missing), "{err}");
}

#[test]
fn a_file_that_is_not_a_weight_bundle_is_refused() {
    assert!(ModelBuilder::new(Load::Fit).push(&[0u8; 64]).is_err());
}
