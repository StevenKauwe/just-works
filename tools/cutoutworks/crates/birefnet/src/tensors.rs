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

/// A safetensors file's tensors, left where they are in its bytes.
pub struct Tensors<'a> {
    entries: BTreeMap<String, Entry>,
    data: &'a [u8],
}

impl<'a> Tensors<'a> {
    pub fn read(file: &'a [u8]) -> Result<Self, String> {
        let wrong = |why: &str| format!("not a safetensors file: {why}");
        let (length, rest) = file.split_first_chunk().ok_or_else(|| wrong("too short"))?;
        let length =
            usize::try_from(u64::from_le_bytes(*length)).map_err(|_| wrong("too long a header"))?;
        let (header, data) = rest
            .split_at_checked(length)
            .ok_or_else(|| wrong("its header is cut short"))?;
        let mut header: BTreeMap<String, serde_json::Value> =
            serde_json::from_slice(header).map_err(|e| wrong(&e.to_string()))?;
        header.remove("__metadata__");
        let mut entries = BTreeMap::new();
        for (name, entry) in header {
            let entry: Entry = serde_json::from_value(entry).map_err(|e| wrong(&e.to_string()))?;
            let [from, to] = entry.data_offsets;
            if from > to || to > data.len() {
                return Err(wrong(&format!("{name} is cut short")));
            }
            entries.insert(name, entry);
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
        let count: usize = shape.iter().product();
        let wide = match entry.dtype.as_str() {
            "BF16" => 2,
            "F32" => 4,
            other => return Err(format!("{name} holds {other}, not BF16 or F32")),
        };
        if entry.shape != shape || bytes.len() != count * wide {
            return Err(format!("{name} is {:?}, not {shape:?}", entry.shape));
        }
        Ok(if wide == 2 {
            bytes
                .as_chunks::<2>()
                .0
                .iter()
                .map(|b| bf16::from_le_bytes(*b).to_f32())
                .collect()
        } else {
            bytes
                .as_chunks::<4>()
                .0
                .iter()
                .map(|b| f32::from_le_bytes(*b))
                .collect()
        })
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

/// Whether [`pack`] turns this tensor into FP4: the backbone's matrices, which are 97 of each 100 weights.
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

/// The author's file (safetensors, 16 bits a weight) with the backbone's matrices as FP4: each `x.weight` becomes
/// `x.weight.codes` and `x.weight.scales`. Everything else is copied as it is.
pub fn pack(file: &[u8]) -> Result<Vec<u8>, String> {
    let tensors = Tensors::read(file)?;
    let mut header = BTreeMap::new();
    let mut data = Vec::new();
    let mut add = |name: String, dtype: &str, shape: Vec<usize>, bytes: &[u8]| {
        let from = data.len();
        data.extend_from_slice(bytes);
        let entry = Entry {
            dtype: dtype.into(),
            shape,
            data_offsets: [from, data.len()],
        };
        header.insert(name, entry);
    };
    // Scales first: they are 4 bytes wide, and safetensors keeps numbers at multiples of their size.
    let mut codes = Vec::new();
    for name in tensors.entries.keys().filter(|n| packed(n)) {
        let shape = &tensors.get(name)?.0.shape;
        let &[rows, inputs] = shape.as_slice() else {
            return Err(format!("{name} is not a matrix"));
        };
        let (made, scales) = fp4::encode(&tensors.floats(name, shape)?, inputs, None);
        let scales: Vec<u8> = scales.iter().flat_map(|s| s.to_le_bytes()).collect();
        add(format!("{name}.scales"), "F32", vec![rows], &scales);
        codes.push((format!("{name}.codes"), made));
    }
    for (name, entry) in tensors.entries.iter().filter(|(n, _)| !packed(n)) {
        add(
            name.clone(),
            &entry.dtype,
            entry.shape.clone(),
            tensors.get(name)?.1,
        );
    }
    for (name, made) in codes {
        add(name, "U8", vec![made.len()], &made);
    }
    let mut header = serde_json::to_vec(&header).expect("plain names and numbers");
    header.resize(header.len().next_multiple_of(8), b' ');
    let mut out = (header.len() as u64).to_le_bytes().to_vec();
    out.extend(header);
    out.extend(data);
    Ok(out)
}
