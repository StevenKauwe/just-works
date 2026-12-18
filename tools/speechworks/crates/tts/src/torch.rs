//! Reads the PyTorch checkpoints Kokoro is published as (`torch.save` zip archives of float32
//! tensors) straight from their bytes, so native builds and the browser load the same files.
//!
//! Only what those files use is supported: uncompressed zip entries, pickle protocol 2 with
//! (ordered) dicts of tensors, and `FloatStorage`. Anything else is an error, never a guess.

use std::collections::{BTreeMap, HashMap};

use crate::{Error, Result};

/// A float32 tensor: its shape and its values in row-major order.
#[derive(Clone, Debug)]
pub struct Tensor {
    pub shape: Vec<usize>,
    pub data: Vec<f32>,
}

/// Every tensor in a checkpoint by its dotted name. Nested dicts join their keys with `.`, and
/// the `module.` that `DataParallel` adds is dropped: `bert.module.encoder.x` reads `bert.encoder.x`.
/// A checkpoint that is a single tensor is named `""`.
pub fn load(bytes: &[u8]) -> Result<BTreeMap<String, Tensor>> {
    let files = zip_entries(bytes)?;
    let (pkl_name, pkl) = files
        .iter()
        .find(|(name, _)| name.ends_with("/data.pkl") || **name == "data.pkl")
        .ok_or_else(|| bad("no data.pkl in the checkpoint"))?;
    let prefix = &pkl_name[..pkl_name.len() - "data.pkl".len()];
    let root = Unpickler::new(pkl).run()?;
    let mut out = BTreeMap::new();
    flatten("", &root, &mut |name, t| {
        let file = format!("{prefix}data/{}", t.storage);
        let raw = files
            .get(file.as_str())
            .ok_or_else(|| bad(format!("missing tensor storage {file}")))?;
        out.insert(name.to_string(), t.read(raw)?);
        Ok(())
    })?;
    Ok(out)
}

fn bad(msg: impl Into<String>) -> Error {
    Error::Weights(msg.into())
}

fn flatten(name: &str, v: &Value, f: &mut dyn FnMut(&str, &TensorRef) -> Result<()>) -> Result<()> {
    match v {
        Value::Tensor(t) => f(name, t),
        Value::Dict(items) => {
            for (k, v) in items {
                let Value::Str(k) = k else {
                    return Err(bad("a checkpoint dict key is not a string"));
                };
                let k = k.strip_prefix("module.").unwrap_or(k);
                let child = if name.is_empty() {
                    k.to_string()
                } else {
                    format!("{name}.{k}")
                };
                flatten(&child, v, f)?;
            }
            Ok(())
        }
        _ => Ok(()),
    }
}

/// The stored, uncompressed files of a zip archive by name.
fn zip_entries(b: &[u8]) -> Result<HashMap<&str, &[u8]>> {
    let u16_at = |i: usize| -> Result<usize> {
        b.get(i..i + 2)
            .map(|s| u16::from_le_bytes([s[0], s[1]]) as usize)
            .ok_or_else(|| bad("truncated zip"))
    };
    let u32_at = |i: usize| -> Result<usize> {
        b.get(i..i + 4)
            .map(|s| u32::from_le_bytes([s[0], s[1], s[2], s[3]]) as usize)
            .ok_or_else(|| bad("truncated zip"))
    };
    // End of central directory: 22 bytes plus a comment of at most 64 KiB.
    let lowest = b.len().saturating_sub(22 + 65535);
    let eocd = (lowest..b.len().saturating_sub(21))
        .rev()
        .find(|&i| b[i..i + 4] == [0x50, 0x4b, 0x05, 0x06])
        .ok_or_else(|| bad("not a zip archive (is this a torch.save checkpoint?)"))?;
    let count = u16_at(eocd + 10)?;
    let mut at = u32_at(eocd + 16)?;
    if at == 0xffff_ffff {
        return Err(bad("zip64 checkpoints are not supported"));
    }
    let mut files = HashMap::new();
    for _ in 0..count {
        if u32_at(at)? != 0x0201_4b50 {
            return Err(bad("corrupt zip central directory"));
        }
        let method = u16_at(at + 10)?;
        let size = u32_at(at + 20)?;
        let (name_len, extra_len, comment_len) =
            (u16_at(at + 28)?, u16_at(at + 30)?, u16_at(at + 32)?);
        let local = u32_at(at + 42)?;
        let name = std::str::from_utf8(&b[at + 46..at + 46 + name_len])
            .map_err(|_| bad("zip entry name is not UTF-8"))?;
        if method != 0 {
            return Err(bad(format!(
                "{name} is compressed; torch.save stores files"
            )));
        }
        if u32_at(local)? != 0x0403_4b50 {
            return Err(bad("corrupt zip local header"));
        }
        let start = local + 30 + u16_at(local + 26)? + u16_at(local + 28)?;
        let data = b
            .get(start..start + size)
            .ok_or_else(|| bad("truncated zip entry"))?;
        files.insert(name, data);
        at += 46 + name_len + extra_len + comment_len;
    }
    Ok(files)
}

#[derive(Clone, Debug)]
struct TensorRef {
    storage: String,
    offset: usize,
    shape: Vec<usize>,
    stride: Vec<usize>,
}

impl TensorRef {
    fn read(&self, raw: &[u8]) -> Result<Tensor> {
        let values: Vec<f32> = raw
            .as_chunks::<4>()
            .0
            .iter()
            .map(|c| f32::from_le_bytes(*c))
            .collect();
        let n: usize = self.shape.iter().product();
        let mut data = Vec::with_capacity(n);
        let mut index = vec![0usize; self.shape.len()];
        for _ in 0..n {
            let at = self.offset
                + index
                    .iter()
                    .zip(&self.stride)
                    .map(|(i, s)| i * s)
                    .sum::<usize>();
            data.push(
                *values
                    .get(at)
                    .ok_or_else(|| bad("tensor reaches past its storage"))?,
            );
            for d in (0..index.len()).rev() {
                index[d] += 1;
                if index[d] < self.shape[d] {
                    break;
                }
                index[d] = 0;
            }
        }
        Ok(Tensor {
            shape: self.shape.clone(),
            data,
        })
    }
}

#[derive(Clone, Debug)]
enum Value {
    None,
    Bool,
    Int(i64),
    Float,
    Str(String),
    Tuple(Vec<Value>),
    List(Vec<Value>),
    Dict(Vec<(Value, Value)>),
    Global(String),
    Storage(String),
    Tensor(TensorRef),
    Mark,
}

struct Unpickler<'a> {
    b: &'a [u8],
    at: usize,
    stack: Vec<Value>,
    memo: HashMap<u32, Value>,
}

impl<'a> Unpickler<'a> {
    fn new(b: &'a [u8]) -> Self {
        Self {
            b,
            at: 0,
            stack: Vec::new(),
            memo: HashMap::new(),
        }
    }

    fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        let s = self
            .b
            .get(self.at..self.at + n)
            .ok_or_else(|| bad("truncated pickle"))?;
        self.at += n;
        Ok(s)
    }

    fn u32(&mut self) -> Result<u32> {
        let s = self.take(4)?;
        Ok(u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
    }

    fn line(&mut self) -> Result<String> {
        let end = self.b[self.at..]
            .iter()
            .position(|&c| c == b'\n')
            .ok_or_else(|| bad("truncated pickle"))?;
        let s = String::from_utf8_lossy(&self.b[self.at..self.at + end]).into_owned();
        self.at += end + 1;
        Ok(s)
    }

    fn pop(&mut self) -> Result<Value> {
        self.stack
            .pop()
            .ok_or_else(|| bad("pickle stack underflow"))
    }

    fn pop_mark(&mut self) -> Result<Vec<Value>> {
        let mark = self
            .stack
            .iter()
            .rposition(|v| matches!(v, Value::Mark))
            .ok_or_else(|| bad("pickle MARK missing"))?;
        let items = self.stack.split_off(mark + 1);
        self.stack.pop();
        Ok(items)
    }

    fn top_dict(&mut self) -> Result<&mut Vec<(Value, Value)>> {
        match self.stack.last_mut() {
            Some(Value::Dict(d)) => Ok(d),
            _ => Err(bad("pickle SETITEM on something that is not a dict")),
        }
    }

    fn run(mut self) -> Result<Value> {
        loop {
            let op = self.take(1)?[0];
            match op {
                0x80 => {
                    self.take(1)?;
                }
                b'.' => return self.pop(),
                b'c' => {
                    let module = self.line()?;
                    let name = self.line()?;
                    self.stack.push(Value::Global(format!("{module}.{name}")));
                }
                b'q' => {
                    let i = self.take(1)?[0] as u32;
                    let v = self.stack.last().cloned().ok_or_else(|| bad("empty"))?;
                    self.memo.insert(i, v);
                }
                b'r' => {
                    let i = self.u32()?;
                    let v = self.stack.last().cloned().ok_or_else(|| bad("empty"))?;
                    self.memo.insert(i, v);
                }
                b'h' | b'j' => {
                    let i = if op == b'h' {
                        self.take(1)?[0] as u32
                    } else {
                        self.u32()?
                    };
                    let v = self
                        .memo
                        .get(&i)
                        .cloned()
                        .ok_or_else(|| bad("pickle memo miss"))?;
                    self.stack.push(v);
                }
                b'(' => self.stack.push(Value::Mark),
                b't' => {
                    let items = self.pop_mark()?;
                    self.stack.push(Value::Tuple(items));
                }
                b')' => self.stack.push(Value::Tuple(vec![])),
                0x85..=0x87 => {
                    let n = (op - 0x84) as usize;
                    let at = self
                        .stack
                        .len()
                        .checked_sub(n)
                        .ok_or_else(|| bad("pickle stack underflow"))?;
                    let items = self.stack.split_off(at);
                    self.stack.push(Value::Tuple(items));
                }
                b'}' => self.stack.push(Value::Dict(vec![])),
                b']' => self.stack.push(Value::List(vec![])),
                b'a' => {
                    let v = self.pop()?;
                    match self.stack.last_mut() {
                        Some(Value::List(l)) => l.push(v),
                        _ => return Err(bad("pickle APPEND on a non-list")),
                    }
                }
                b'e' => {
                    let items = self.pop_mark()?;
                    match self.stack.last_mut() {
                        Some(Value::List(l)) => l.extend(items),
                        _ => return Err(bad("pickle APPENDS on a non-list")),
                    }
                }
                b's' => {
                    let v = self.pop()?;
                    let k = self.pop()?;
                    self.top_dict()?.push((k, v));
                }
                b'u' => {
                    let items = self.pop_mark()?;
                    let mut it = items.into_iter();
                    let d = self.top_dict()?;
                    while let (Some(k), Some(v)) = (it.next(), it.next()) {
                        d.push((k, v));
                    }
                }
                b'J' => {
                    let v = self.u32()? as i32;
                    self.stack.push(Value::Int(v as i64));
                }
                b'K' => {
                    let v = self.take(1)?[0];
                    self.stack.push(Value::Int(v as i64));
                }
                b'M' => {
                    let s = self.take(2)?;
                    self.stack
                        .push(Value::Int(u16::from_le_bytes([s[0], s[1]]) as i64));
                }
                0x8a => {
                    let n = self.take(1)?[0] as usize;
                    let s = self.take(n)?;
                    let mut v: i64 = 0;
                    for (i, byte) in s.iter().enumerate().take(8) {
                        v |= (*byte as i64) << (8 * i);
                    }
                    if n > 0 && n < 8 && s[n - 1] & 0x80 != 0 {
                        v -= 1 << (8 * n);
                    }
                    self.stack.push(Value::Int(v));
                }
                b'G' => {
                    self.take(8)?;
                    self.stack.push(Value::Float);
                }
                b'X' => {
                    let n = self.u32()? as usize;
                    let s = String::from_utf8_lossy(self.take(n)?).into_owned();
                    self.stack.push(Value::Str(s));
                }
                0x8c => {
                    let n = self.take(1)?[0] as usize;
                    let s = String::from_utf8_lossy(self.take(n)?).into_owned();
                    self.stack.push(Value::Str(s));
                }
                b'N' => self.stack.push(Value::None),
                0x88 | 0x89 => self.stack.push(Value::Bool),
                b'Q' => {
                    let pid = self.pop()?;
                    self.stack.push(persistent(pid)?);
                }
                b'R' => {
                    let args = self.pop()?;
                    let f = self.pop()?;
                    self.stack.push(reduce(f, args)?);
                }
                b'b' => {
                    // BUILD sets an object's state; the state of the dicts here is metadata.
                    self.pop()?;
                }
                _ => return Err(bad(format!("unsupported pickle opcode 0x{op:02x}"))),
            }
        }
    }
}

fn persistent(pid: Value) -> Result<Value> {
    let Value::Tuple(items) = pid else {
        return Err(bad("unexpected persistent id"));
    };
    match items.as_slice() {
        [Value::Str(kind), Value::Global(ty), Value::Str(key), ..] if kind == "storage" => {
            if ty != "torch.FloatStorage" {
                return Err(bad(format!("{ty} tensors are not supported, only float32")));
            }
            Ok(Value::Storage(key.clone()))
        }
        _ => Err(bad("unexpected persistent id")),
    }
}

fn ints(v: &Value) -> Result<Vec<usize>> {
    match v {
        Value::Tuple(items) => items
            .iter()
            .map(|i| match i {
                Value::Int(i) if *i >= 0 => Ok(*i as usize),
                _ => Err(bad("tensor shape is not a tuple of sizes")),
            })
            .collect(),
        _ => Err(bad("tensor shape is not a tuple")),
    }
}

fn reduce(f: Value, args: Value) -> Result<Value> {
    let Value::Global(name) = f else {
        return Err(bad("pickle REDUCE of a non-callable"));
    };
    let Value::Tuple(args) = args else {
        return Err(bad("pickle REDUCE arguments are not a tuple"));
    };
    match name.as_str() {
        "collections.OrderedDict" => Ok(Value::Dict(vec![])),
        "torch._utils._rebuild_tensor_v2" => match args.as_slice() {
            [
                Value::Storage(storage),
                Value::Int(offset),
                shape,
                stride,
                ..,
            ] => Ok(Value::Tensor(TensorRef {
                storage: storage.clone(),
                offset: *offset as usize,
                shape: ints(shape)?,
                stride: ints(stride)?,
            })),
            _ => Err(bad("unexpected tensor arguments")),
        },
        "torch._utils._rebuild_parameter" => args
            .into_iter()
            .next()
            .ok_or_else(|| bad("empty parameter")),
        _ => Err(bad(format!("unsupported pickled object {name}"))),
    }
}
