//! Named tensors in a safetensors file: read, and written with the backbone's weights at 4 bits.
use crate::fp4;
use half::bf16;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Serialize, Deserialize)]
struct Entry {
    dtype: String,
    shape: Vec<usize>,
    data_offsets: [usize; 2],
}

fn wrong(why: &str) -> String {
    format!("not a safetensors file: {why}")
}

/// Where the header ends and the tensors start, from the file's first 8 bytes.
fn header_end(length: [u8; 8]) -> Result<usize, String> {
    // The format's own limit.
    match u64::from_le_bytes(length) {
        length @ 1..=100_000_000 => Ok(8 + length as usize),
        _ => Err(wrong("no header of a sound length")),
    }
}

fn entries(header: &[u8]) -> Result<BTreeMap<String, Entry>, String> {
    let mut header: BTreeMap<String, serde_json::Value> =
        serde_json::from_slice(header).map_err(|e| wrong(&e.to_string()))?;
    header.remove("__metadata__");
    let sound = |(name, entry)| {
        let entry: Entry = serde_json::from_value(entry).map_err(|e| wrong(&e.to_string()))?;
        match entry.data_offsets {
            [from, to] if from <= to => Ok((name, entry)),
            _ => Err(wrong(&format!("{name} ends before it starts"))),
        }
    };
    header.into_iter().map(sound).collect()
}

/// A tensor's bytes as numbers.
fn numbers(name: &str, entry: &Entry, bytes: &[u8]) -> Result<Vec<f32>, String> {
    let numbers: Vec<f32> = match entry.dtype.as_str() {
        "BF16" => bytes
            .as_chunks()
            .0
            .iter()
            .map(|b| bf16::from_le_bytes(*b).to_f32())
            .collect(),
        "F32" => bytes
            .as_chunks()
            .0
            .iter()
            .map(|b| f32::from_le_bytes(*b))
            .collect(),
        other => return Err(format!("{name} holds {other}, not BF16 or F32")),
    };
    if numbers.len() != entry.shape.iter().product::<usize>() {
        return Err(format!("{name} is not {:?} numbers", entry.shape));
    }
    Ok(numbers)
}

/// A safetensors file's tensors, left where they are in its bytes.
pub struct Tensors<'a> {
    entries: BTreeMap<String, Entry>,
    data: &'a [u8],
}

impl<'a> Tensors<'a> {
    pub fn read(file: &'a [u8]) -> Result<Self, String> {
        let length = file.first_chunk().ok_or_else(|| wrong("too short"))?;
        let (header, data) = file
            .split_at_checked(header_end(*length)?)
            .ok_or_else(|| wrong("its header is cut short"))?;
        let entries = entries(&header[8..])?;
        if let Some((name, _)) = entries.iter().find(|(_, e)| e.data_offsets[1] > data.len()) {
            return Err(wrong(&format!("{name} is cut short")));
        }
        Ok(Self { entries, data })
    }

    fn get(&self, name: &str) -> Result<(&Entry, &'a [u8]), String> {
        let entry = self
            .entries
            .get(name)
            .ok_or_else(|| format!("no tensor {name}"))?;
        let [from, to] = entry.data_offsets;
        Ok((entry, &self.data[from..to]))
    }

    /// The numbers of `name`, which must be of this shape.
    pub fn floats(&self, name: &str, shape: &[usize]) -> Result<Vec<f32>, String> {
        let (entry, bytes) = self.get(name)?;
        if entry.shape != shape {
            return Err(format!("{name} is {:?}, not {shape:?}", entry.shape));
        }
        numbers(name, entry, bytes)
    }

    pub fn has(&self, name: &str) -> bool {
        self.entries.contains_key(name)
    }

    /// The bytes of `name`, which must be so many.
    pub fn bytes(&self, name: &str, count: usize) -> Result<Vec<u8>, String> {
        let (entry, bytes) = self.get(name)?;
        if entry.dtype != "U8" || bytes.len() != count {
            return Err(format!(
                "{name} is {} bytes of {}, not {count} of U8",
                bytes.len(),
                entry.dtype
            ));
        }
        Ok(bytes.to_vec())
    }
}

/// Whether [`Packer`] turns this tensor into FP4: the backbone's matrices, which are 97 of each 100 weights.
fn packed(name: &str) -> bool {
    name.contains(".blocks.")
        && [
            "attn.qkv.weight",
            "attn.proj.weight",
            "mlp.fc1.weight",
            "mlp.fc2.weight",
        ]
        .iter()
        .any(|end| name.ends_with(end))
}

/// The most bytes of tensors a [`Packer`] takes: room for any network an engine in 4 GB of memory could run.
const MOST: usize = 2_000_000_000;

/// Turns the authors' file (safetensors, 16 bits a weight) into one with the backbone's matrices as FP4, a piece at a
/// time as it is read or downloaded: it holds the result and the tensor on its way, not the whole file. Each
/// `x.weight` becomes `x.weight.codes` and `x.weight.scales`; everything else is copied as it is.
#[derive(Default)]
pub struct Packer {
    /// What was given and not used yet: the header, until it is whole, then a tensor.
    held: Vec<u8>,
    plan: Option<Plan>,
}

/// Known once the header is read.
struct Plan {
    /// The tensors to come, the next one last.
    left: Vec<Task>,
    out: Vec<u8>,
}

struct Task {
    name: String,
    entry: Entry,
    /// Where in the result it goes: the tensor, or its scales and its codes.
    to: Vec<usize>,
}

impl Packer {
    /// The next bytes of the file, however many.
    pub fn push(&mut self, mut bytes: &[u8]) -> Result<(), String> {
        while !bytes.is_empty() {
            let need = match &self.plan {
                Some(plan) => match plan.left.last() {
                    Some(Task { entry, .. }) => entry.data_offsets[1] - entry.data_offsets[0],
                    None => return Err("there is more after the last tensor".into()),
                },
                None => match self.held.first_chunk() {
                    Some(length) => header_end(*length)?,
                    None => 8,
                },
            };
            let (now, rest) = bytes.split_at(bytes.len().min(need - self.held.len()));
            self.held.extend_from_slice(now);
            bytes = rest;
            if self.held.len() == need {
                self.take()?;
            }
        }
        Ok(())
    }

    /// Use what is held: the header's length, the header or a tensor, whole.
    fn take(&mut self) -> Result<(), String> {
        let Some(plan) = &mut self.plan else {
            if self.held.len() > 8 {
                self.plan = Some(Plan::new(&self.held[8..])?);
                self.held.clear();
            }
            return Ok(());
        };
        let Task { name, entry, to } = plan.left.pop().expect("push saw it");
        let mut put =
            |at: usize, bytes: &[u8]| plan.out[at..][..bytes.len()].copy_from_slice(bytes);
        match to.as_slice() {
            &[scales, codes] => {
                let (made, factors) =
                    fp4::encode(&numbers(&name, &entry, &self.held)?, entry.shape[1]);
                for (i, factor) in factors.iter().enumerate() {
                    put(scales + 4 * i, &factor.to_le_bytes());
                }
                put(codes, &made);
            }
            at => put(at[0], &self.held),
        }
        self.held.clear();
        Ok(())
    }

    /// The packed file, once all of the authors' has been given.
    pub fn finish(self) -> Result<Vec<u8>, String> {
        match self.plan {
            Some(plan) if plan.left.is_empty() => Ok(plan.out),
            _ => Err("the file is cut short".into()),
        }
    }
}

impl Plan {
    fn new(header: &[u8]) -> Result<Self, String> {
        let entries = entries(header)?;
        let mut spans: Vec<_> = entries.iter().map(|(n, e)| (e.data_offsets, n)).collect();
        spans.sort();
        let mut at = 0;
        for ([from, to], name) in spans {
            if from != at || to == from || to > MOST {
                return Err(format!("{name} is not where the tensor before it ends"));
            }
            at = to;
        }
        let mut made = BTreeMap::new();
        let mut places: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
        let mut size = 0;
        let mut add = |of, name: String, dtype: &str, shape: Vec<usize>, bytes: usize| {
            let data_offsets = [size, size + bytes];
            places.entry(of).or_default().push(size);
            size += bytes;
            let dtype = dtype.into();
            made.insert(
                name,
                Entry {
                    dtype,
                    shape,
                    data_offsets,
                },
            );
        };
        // Scales first: they are 4 bytes wide, and safetensors keeps numbers at multiples of their size.
        let matrices = || entries.iter().filter(|(name, _)| packed(name));
        for (name, entry) in matrices() {
            let &[rows, inputs] = entry.shape.as_slice() else {
                return Err(format!("{name} is not a matrix"));
            };
            let [from, to] = entry.data_offsets;
            let count = rows.checked_mul(inputs).unwrap_or(usize::MAX);
            if count > to - from || !inputs.is_multiple_of(fp4::BLOCK) {
                return Err(format!("{name} is not {rows} × {inputs} numbers"));
            }
            add(name, format!("{name}.scales"), "F32", vec![rows], 4 * rows);
        }
        for (name, entry) in entries.iter().filter(|(name, _)| !packed(name)) {
            let [from, to] = entry.data_offsets;
            add(
                name,
                name.clone(),
                &entry.dtype,
                entry.shape.clone(),
                to - from,
            );
        }
        for (name, entry) in matrices() {
            let bytes = fp4::size(entry.shape[0], entry.shape[1]);
            add(name, format!("{name}.codes"), "U8", vec![bytes], bytes);
        }
        let mut header = serde_json::to_vec(&made).expect("plain names and numbers");
        header.resize(header.len().next_multiple_of(8), b' ');
        let mut out = (header.len() as u64).to_le_bytes().to_vec();
        out.extend(header);
        let start = out.len();
        out.resize(start + size, 0);

        let place = |name: &str| places[name].iter().map(|at| start + at).collect();
        let mut left: Vec<Task> = entries
            .iter()
            .map(|(name, _)| (name.clone(), place(name)))
            .collect::<Vec<_>>()
            .into_iter()
            .zip(entries.into_values())
            .map(|((name, to), entry)| Task { name, entry, to })
            .collect();
        // The next one last.
        left.sort_by_key(|task| std::cmp::Reverse(task.entry.data_offsets));
        Ok(Self { left, out })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(header: &str, data: &[u8]) -> Vec<u8> {
        let length = (header.len() as u64).to_le_bytes();
        [&length, header.as_bytes(), data].concat()
    }

    /// A matrix the packer turns into FP4 and a vector it keeps, the matrix second in the file and first by name.
    fn small() -> (Vec<u8>, Vec<f32>) {
        let weights: Vec<f32> = (0..16 * 32).map(|i| (i % 13) as f32 / 8. - 0.75).collect();
        let header = r#"{"__metadata__":{"format":"pt"},
            "z.bias":{"dtype":"F32","shape":[2],"data_offsets":[0,8]},
            "bb.blocks.0.mlp.fc1.weight":{"dtype":"BF16","shape":[16,32],"data_offsets":[8,1032]}}"#;
        let mut data: Vec<u8> = [1f32, 2.].iter().flat_map(|v| v.to_le_bytes()).collect();
        data.extend(
            weights
                .iter()
                .flat_map(|&w| bf16::from_f32(w).to_le_bytes()),
        );
        (file(header, &data), weights)
    }

    fn pack(file: &[u8], piece: usize) -> Result<Vec<u8>, String> {
        let mut packer = Packer::default();
        for piece in file.chunks(piece) {
            packer.push(piece)?;
        }
        packer.finish()
    }

    #[test]
    fn packs_the_same_in_pieces_of_any_size() {
        let (file, weights) = small();
        let whole = pack(&file, file.len()).unwrap();
        for piece in [1, 7, 100, 1030] {
            assert!(pack(&file, piece).unwrap() == whole, "in pieces of {piece}");
        }
        let packed = Tensors::read(&whole).unwrap();
        assert_eq!(packed.floats("z.bias", &[2]).unwrap(), [1., 2.]);
        let (codes, scales) = fp4::encode(&weights, 32);
        let name = "bb.blocks.0.mlp.fc1.weight";
        assert_eq!(
            packed.floats(&format!("{name}.scales"), &[16]).unwrap(),
            scales
        );
        assert_eq!(
            packed.bytes(&format!("{name}.codes"), codes.len()).unwrap(),
            codes
        );
    }

    #[test]
    fn refuses_what_is_not_the_file() {
        let (good, _) = small();
        let more = [&good[..], &[0]].concat();
        let page = b"<!doctype html><title>Not found</title>";
        let one = |entry: &str| {
            file(
                &format!("{{\"bb.blocks.0.attn.proj.weight\":{entry}}}"),
                &[0; 64],
            )
        };
        for (bad, why) in [
            (&good[..good.len() - 1], "cut short"),
            (&good[..5], "cut short"),
            (&[], "cut short"),
            (&more, "more after"),
            (page, "no header"),
            (
                &one(r#"{"dtype":"BF16","shape":[2,16],"data_offsets":[8,72]}"#),
                "where the tensor",
            ),
            (
                &one(r#"{"dtype":"BF16","shape":[2,16],"data_offsets":[64,0]}"#),
                "ends before",
            ),
            (
                &one(r#"{"dtype":"BF16","shape":[4000000000,16],"data_offsets":[0,64]}"#),
                "numbers",
            ),
            (
                &one(r#"{"dtype":"BF16","shape":[4,8],"data_offsets":[0,64]}"#),
                "numbers",
            ),
            (
                &one(r#"{"dtype":"I8","shape":[4,16],"data_offsets":[0,64]}"#),
                "I8",
            ),
        ] {
            let said = pack(bad, 9).unwrap_err();
            assert!(said.contains(why), "{said:?}, not {why:?}");
        }
    }
}
