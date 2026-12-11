//! Reads the tensors of a PyTorch checkpoint (`torch.save` zip format) without unpickling it.
//!
//! A checkpoint's `data.pkl` is a pickle program, and running one can run any code. This reader
//! interprets only the opcodes `torch.save` emits for a state dict, and accepts only the handful
//! of globals a state dict needs (OrderedDict, tensor and parameter rebuilders, storage types).
//! Anything else is an error, so a checkpoint can describe tensors and nothing more.

use anyhow::{bail, ensure, Context, Result};
use std::collections::HashMap;
use std::fs::File;
use std::io::{BufReader, Read};
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DType {
    F16,
    BF16,
    F32,
}

impl DType {
    fn size(self) -> usize {
        match self {
            Self::F16 | Self::BF16 => 2,
            Self::F32 => 4,
        }
    }
}

/// Where a tensor's values are: a storage file in the zip, an element offset, shape and strides.
#[derive(Debug, Clone)]
pub struct TensorRef {
    pub dtype: DType,
    pub storage: String,
    pub storage_numel: usize,
    pub offset: usize,
    pub shape: Vec<usize>,
    pub stride: Vec<usize>,
}

impl TensorRef {
    pub fn numel(&self) -> usize {
        self.shape.iter().product()
    }
}

pub struct Checkpoint {
    zip: zip::ZipArchive<BufReader<File>>,
    prefix: String,
    /// Tensors by their state-dict key. A checkpoint that wraps the state dict
    /// (`{"state_dict": {...}}`) is unwrapped.
    pub tensors: HashMap<String, TensorRef>,
}

impl Checkpoint {
    pub fn open(path: &Path) -> Result<Self> {
        let file = File::open(path).with_context(|| format!("could not open {}", path.display()))?;
        let mut zip =
            zip::ZipArchive::new(BufReader::new(file)).context("not a PyTorch checkpoint (expected a zip)")?;
        let pkl = (0..zip.len())
            .filter_map(|i| zip.name_for_index(i).map(str::to_string))
            .find(|n| n.ends_with("/data.pkl") && n.matches('/').count() == 1)
            .context("not a PyTorch checkpoint (no data.pkl)")?;
        let prefix = pkl.trim_end_matches("data.pkl").to_string();
        let mut program = Vec::new();
        let mut entry = zip.by_name(&pkl)?;
        ensure!(entry.size() < 64 << 20, "data.pkl is implausibly large");
        entry.read_to_end(&mut program)?;
        drop(entry);
        let root = Machine::default().run(&program)?;
        let mut tensors = HashMap::new();
        collect(&root, &mut tensors)?;
        ensure!(!tensors.is_empty(), "the checkpoint holds no tensors");
        Ok(Self { zip, prefix, tensors })
    }

    /// The tensor's values as float32 in row-major order (whatever its strides and dtype).
    pub fn f32(&mut self, key: &str) -> Result<Vec<f32>> {
        let t = self.tensors.get(key).with_context(|| format!("the checkpoint has no tensor {key:?}"))?.clone();
        let size = t.dtype.size();
        let mut raw = Vec::new();
        let mut entry = self.zip.by_name(&format!("{}data/{}", self.prefix, t.storage))?;
        ensure!(entry.size() == (t.storage_numel * size) as u64, "storage {} has the wrong size", t.storage);
        entry.read_to_end(&mut raw)?;
        let at = |i: usize| -> f32 {
            let b = &raw[i * size..(i + 1) * size];
            match t.dtype {
                DType::F32 => f32::from_le_bytes([b[0], b[1], b[2], b[3]]),
                DType::F16 => f16_to_f32(u16::from_le_bytes([b[0], b[1]])),
                DType::BF16 => f32::from_bits((u16::from_le_bytes([b[0], b[1]]) as u32) << 16),
            }
        };
        let n = t.numel();
        // the furthest element must lie inside the storage
        let last = t.offset + t.shape.iter().zip(&t.stride).map(|(&d, &s)| d.saturating_sub(1) * s).sum::<usize>();
        ensure!(n == 0 || last < t.storage_numel, "tensor {key:?} reaches past its storage");
        let mut out = Vec::with_capacity(n);
        let mut idx = vec![0usize; t.shape.len()];
        for _ in 0..n {
            out.push(at(t.offset + idx.iter().zip(&t.stride).map(|(i, s)| i * s).sum::<usize>()));
            for d in (0..idx.len()).rev() {
                idx[d] += 1;
                if idx[d] < t.shape[d] {
                    break;
                }
                idx[d] = 0;
            }
        }
        Ok(out)
    }
}

/// Where a model's weights come from when we may not redistribute them: the author's checkpoint,
/// and where each tensor goes in the `.weights` file the model's ONNX graph points into.
/// Written by tools/model-lab/export_roformer.py --graph-only, into the model's json.
#[derive(Debug, Clone, serde::Deserialize)]
pub struct WeightsSource {
    /// The author's checkpoint, at a fixed revision.
    pub url: String,
    pub size: u64,
    pub sha256: String,
    /// The file to build next to the model, its size and SHA-256 once built.
    pub file: String,
    pub file_size: u64,
    pub file_sha256: String,
    pub tensors: Vec<WeightsTensor>,
}

#[derive(Debug, Clone, serde::Deserialize)]
pub struct WeightsTensor {
    pub key: String,
    pub offset: u64,
    pub shape: Vec<usize>,
}

/// Builds the `.weights` file from the checkpoint: each tensor as float32 little-endian at its
/// offset, zeros between. The caller checks the result against `file_sha256`.
pub fn build_weights(ckpt: &Path, source: &WeightsSource, out: &Path) -> Result<()> {
    use std::io::{Seek, SeekFrom, Write};
    let mut c = Checkpoint::open(ckpt)?;
    let mut f = std::io::BufWriter::new(File::create(out)?);
    for t in &source.tensors {
        let r = c.tensors.get(&t.key).with_context(|| format!("the checkpoint has no tensor {:?}", t.key))?;
        ensure!(
            r.shape == t.shape,
            "tensor {:?} is {:?} in the checkpoint, {:?} in the model",
            t.key,
            r.shape,
            t.shape
        );
        let end = t.offset + 4 * r.numel() as u64;
        ensure!(end <= source.file_size, "tensor {:?} ends past the weights file", t.key);
        let values = c.f32(&t.key)?;
        f.seek(SeekFrom::Start(t.offset))?;
        let bytes: Vec<u8> = values.iter().flat_map(|v| v.to_le_bytes()).collect();
        f.write_all(&bytes)?;
    }
    let f = f.into_inner()?;
    f.set_len(source.file_size)?;
    f.sync_all()?;
    Ok(())
}

pub fn f16_to_f32(h: u16) -> f32 {
    let sign = ((h >> 15) as u32) << 31;
    let exp = ((h >> 10) & 0x1f) as u32;
    let man = (h & 0x3ff) as u32;
    let bits = match (exp, man) {
        (0, 0) => sign,
        (0, m) => {
            // subnormal: normalise
            let shift = m.leading_zeros() - 21; // bits to move the top set bit to position 10
            sign | ((113 - shift) << 23) | (((m << shift) & 0x3ff) << 13)
        }
        (0x1f, 0) => sign | 0x7f80_0000,
        (0x1f, m) => sign | 0x7f80_0000 | (m << 13),
        (e, m) => sign | ((e + 112) << 23) | (m << 13),
    };
    f32::from_bits(bits)
}

fn collect(v: &Value, out: &mut HashMap<String, TensorRef>) -> Result<()> {
    let Value::Dict(items) = v else { bail!("the checkpoint is not a state dict") };
    let has_tensors = items.iter().any(|(_, v)| matches!(v, Value::Tensor(_)));
    if !has_tensors {
        // a wrapper such as {"state_dict": {...}, "epoch": 3}
        for key in ["state_dict", "model", "model_state_dict"] {
            if let Some((_, inner)) = items.iter().find(|(k, _)| matches!(k, Value::Str(s) if s == key)) {
                return collect(inner, out);
            }
        }
        bail!("the checkpoint holds no state dict");
    }
    for (k, v) in items {
        if let (Value::Str(k), Value::Tensor(t)) = (k, v) {
            out.insert(k.clone(), t.clone());
        }
    }
    Ok(())
}

#[derive(Debug, Clone)]
#[allow(dead_code)] // Bool and Float are parsed to keep the stack right, never read
enum Value {
    None,
    Bool(bool),
    Int(i64),
    Float(f64),
    Str(String),
    Tuple(Vec<Value>),
    List(Vec<Value>),
    Dict(Vec<(Value, Value)>),
    Global(&'static str),
    Storage { dtype: DType, key: String, numel: usize },
    Tensor(TensorRef),
    Mark,
}

/// The globals a state dict may name, and nothing else.
fn global(module: &str, name: &str) -> Result<Value> {
    Ok(Value::Global(match (module, name) {
        ("collections", "OrderedDict") => "OrderedDict",
        ("torch._utils", "_rebuild_tensor_v2") => "rebuild_tensor",
        ("torch._utils", "_rebuild_parameter") => "rebuild_parameter",
        ("torch", "HalfStorage") => "f16",
        ("torch", "BFloat16Storage") => "bf16",
        ("torch", "FloatStorage") => "f32",
        _ => bail!("the checkpoint asks for {module}.{name}, which a plain state dict never needs; not loading it"),
    }))
}

#[derive(Default)]
struct Machine {
    stack: Vec<Value>,
    memo: HashMap<u32, Value>,
}

impl Machine {
    fn pop(&mut self) -> Result<Value> {
        self.stack.pop().context("malformed checkpoint (stack underflow)")
    }

    fn pop_mark(&mut self) -> Result<Vec<Value>> {
        let at = self.stack.iter().rposition(|v| matches!(v, Value::Mark)).context("malformed checkpoint (no mark)")?;
        let items = self.stack.split_off(at + 1);
        self.stack.pop();
        Ok(items)
    }

    fn top(&mut self) -> Result<&mut Value> {
        self.stack.last_mut().context("malformed checkpoint (empty stack)")
    }

    fn run(mut self, p: &[u8]) -> Result<Value> {
        let mut i = 0;
        let take = |i: &mut usize, n: usize| -> Result<&[u8]> {
            let s = p.get(*i..*i + n).context("malformed checkpoint (truncated)")?;
            *i += n;
            Ok(s)
        };
        let u32_at = |b: &[u8]| u32::from_le_bytes([b[0], b[1], b[2], b[3]]);
        loop {
            let op = *take(&mut i, 1)?.first().unwrap();
            match op {
                0x80 => i += 1,            // PROTO
                0x95 => i += 8,            // FRAME
                b'.' => return self.pop(), // STOP
                b'}' => self.stack.push(Value::Dict(Vec::new())),
                b']' => self.stack.push(Value::List(Vec::new())),
                b')' => self.stack.push(Value::Tuple(Vec::new())),
                b'(' => self.stack.push(Value::Mark),
                b'N' => self.stack.push(Value::None),
                0x88 => self.stack.push(Value::Bool(true)),
                0x89 => self.stack.push(Value::Bool(false)),
                b'K' => {
                    let v = take(&mut i, 1)?[0];
                    self.stack.push(Value::Int(v as i64))
                }
                b'M' => {
                    let b = take(&mut i, 2)?;
                    self.stack.push(Value::Int(u16::from_le_bytes([b[0], b[1]]) as i64))
                }
                b'J' => {
                    let b = take(&mut i, 4)?;
                    self.stack.push(Value::Int(i32::from_le_bytes([b[0], b[1], b[2], b[3]]) as i64))
                }
                0x8a => {
                    // LONG1
                    let n = take(&mut i, 1)?[0] as usize;
                    ensure!(n <= 8, "malformed checkpoint (long integer)");
                    let b = take(&mut i, n)?;
                    let mut v: i64 = 0;
                    for (k, &x) in b.iter().enumerate() {
                        v |= (x as i64) << (8 * k);
                    }
                    if n > 0 && n < 8 && b[n - 1] & 0x80 != 0 {
                        v -= 1i64 << (8 * n);
                    }
                    self.stack.push(Value::Int(v))
                }
                b'G' => {
                    let b = take(&mut i, 8)?;
                    self.stack.push(Value::Float(f64::from_be_bytes(b.try_into().unwrap())))
                }
                b'X' => {
                    let n = u32_at(take(&mut i, 4)?) as usize;
                    let s = std::str::from_utf8(take(&mut i, n)?)?.to_string();
                    self.stack.push(Value::Str(s))
                }
                0x8c => {
                    let n = take(&mut i, 1)?[0] as usize;
                    let s = std::str::from_utf8(take(&mut i, n)?)?.to_string();
                    self.stack.push(Value::Str(s))
                }
                b'q' => {
                    let k = take(&mut i, 1)?[0] as u32;
                    let v = self.top()?.clone();
                    self.memo.insert(k, v);
                }
                b'r' => {
                    let k = u32_at(take(&mut i, 4)?);
                    let v = self.top()?.clone();
                    self.memo.insert(k, v);
                }
                0x94 => {
                    // MEMOIZE
                    let k = self.memo.len() as u32;
                    let v = self.top()?.clone();
                    self.memo.insert(k, v);
                }
                b'h' => {
                    let k = take(&mut i, 1)?[0] as u32;
                    let v = self.memo.get(&k).context("malformed checkpoint (memo)")?.clone();
                    self.stack.push(v)
                }
                b'j' => {
                    let k = u32_at(take(&mut i, 4)?);
                    let v = self.memo.get(&k).context("malformed checkpoint (memo)")?.clone();
                    self.stack.push(v)
                }
                b't' => {
                    let items = self.pop_mark()?;
                    self.stack.push(Value::Tuple(items))
                }
                0x85..=0x87 => {
                    let n = (op - 0x84) as usize;
                    ensure!(self.stack.len() >= n, "malformed checkpoint (tuple)");
                    let items = self.stack.split_off(self.stack.len() - n);
                    self.stack.push(Value::Tuple(items))
                }
                b'c' => {
                    // GLOBAL "module\nname\n"
                    let line = |i: &mut usize| -> Result<String> {
                        let end = p[*i..].iter().position(|&b| b == b'\n').context("malformed checkpoint (global)")?;
                        let s = std::str::from_utf8(&p[*i..*i + end])?.to_string();
                        *i += end + 1;
                        Ok(s)
                    };
                    let module = line(&mut i)?;
                    let name = line(&mut i)?;
                    self.stack.push(global(&module, &name)?)
                }
                0x93 => {
                    // STACK_GLOBAL
                    let (Value::Str(name), Value::Str(module)) = (self.pop()?, self.pop()?) else {
                        bail!("malformed checkpoint (global)")
                    };
                    self.stack.push(global(&module, &name)?)
                }
                b'Q' => {
                    // BINPERSID: ('storage', storage type, key, location, numel)
                    let Value::Tuple(pid) = self.pop()? else { bail!("malformed checkpoint (persistent id)") };
                    let storage = match pid.as_slice() {
                        [Value::Str(kind), Value::Global(ty), Value::Str(key), _, Value::Int(numel)]
                            if kind == "storage" =>
                        {
                            let dtype = match *ty {
                                "f16" => DType::F16,
                                "bf16" => DType::BF16,
                                "f32" => DType::F32,
                                _ => bail!("unsupported storage type in the checkpoint"),
                            };
                            ensure!(
                                key.chars().all(|c| c.is_ascii_alphanumeric()),
                                "malformed checkpoint (storage key)"
                            );
                            Value::Storage { dtype, key: key.clone(), numel: usize::try_from(*numel)? }
                        }
                        _ => bail!("malformed checkpoint (persistent id)"),
                    };
                    self.stack.push(storage)
                }
                b'R' => {
                    // REDUCE
                    let Value::Tuple(args) = self.pop()? else { bail!("malformed checkpoint (reduce)") };
                    let Value::Global(f) = self.pop()? else { bail!("malformed checkpoint (reduce)") };
                    let v = match (f, args.as_slice()) {
                        ("OrderedDict", []) => Value::Dict(Vec::new()),
                        (
                            "rebuild_tensor",
                            [Value::Storage { dtype, key, numel }, Value::Int(offset), Value::Tuple(size), Value::Tuple(stride), ..],
                        ) => {
                            let ints = |t: &[Value]| -> Result<Vec<usize>> {
                                t.iter()
                                    .map(|v| match v {
                                        Value::Int(n) => Ok(usize::try_from(*n)?),
                                        _ => bail!("malformed checkpoint (tensor shape)"),
                                    })
                                    .collect()
                            };
                            let (shape, stride) = (ints(size)?, ints(stride)?);
                            ensure!(shape.len() == stride.len(), "malformed checkpoint (tensor strides)");
                            Value::Tensor(TensorRef {
                                dtype: *dtype,
                                storage: key.clone(),
                                storage_numel: *numel,
                                offset: usize::try_from(*offset)?,
                                shape,
                                stride,
                            })
                        }
                        ("rebuild_parameter", [t @ Value::Tensor(_), ..]) => t.clone(),
                        _ => bail!("the checkpoint calls {f} in a way a state dict never does; not loading it"),
                    };
                    self.stack.push(v)
                }
                b'b' => {
                    // BUILD: state for the object below (an OrderedDict's _metadata); not needed
                    self.pop()?;
                }
                b's' => {
                    let v = self.pop()?;
                    let k = self.pop()?;
                    let Value::Dict(d) = self.top()? else { bail!("malformed checkpoint (setitem)") };
                    d.push((k, v))
                }
                b'u' => {
                    let items = self.pop_mark()?;
                    ensure!(items.len() % 2 == 0, "malformed checkpoint (setitems)");
                    let Value::Dict(d) = self.top()? else { bail!("malformed checkpoint (setitems)") };
                    let mut it = items.into_iter();
                    while let (Some(k), Some(v)) = (it.next(), it.next()) {
                        d.push((k, v));
                    }
                }
                b'a' => {
                    let v = self.pop()?;
                    let Value::List(l) = self.top()? else { bail!("malformed checkpoint (append)") };
                    l.push(v)
                }
                b'e' => {
                    let items = self.pop_mark()?;
                    let Value::List(l) = self.top()? else { bail!("malformed checkpoint (appends)") };
                    l.extend(items)
                }
                _ => bail!(
                    "the checkpoint uses pickle opcode {op:#04x}, which a plain state dict never does; not loading it"
                ),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn half_floats() {
        assert_eq!(f16_to_f32(0x3c00), 1.0);
        assert_eq!(f16_to_f32(0xc000), -2.0);
        assert_eq!(f16_to_f32(0x7bff), 65504.0);
        assert_eq!(f16_to_f32(0x0001), 2f32.powi(-24)); // smallest subnormal
        assert_eq!(f16_to_f32(0x03ff), 1023.0 * 2f32.powi(-24)); // largest subnormal
        assert!(f16_to_f32(0x7c00).is_infinite());
        assert!(f16_to_f32(0x7e00).is_nan());
    }

    #[test]
    fn refuses_other_globals() {
        // GLOBAL os.system, then STOP: must fail before anything could run
        let p = b"\x80\x02cos\nsystem\nq\x00.";
        let err = Machine::default().run(p).unwrap_err().to_string();
        assert!(err.contains("os.system"), "{err}");
    }

    #[test]
    fn a_small_state_dict() {
        // OrderedDict([("w", tensor)]) as torch.save writes it, by hand
        let mut p = b"\x80\x02ccollections\nOrderedDict\nq\x00)Rq\x01X\x01\x00\x00\x00wq\x02".to_vec();
        p.extend_from_slice(b"ctorch._utils\n_rebuild_tensor_v2\nq\x03((X\x07\x00\x00\x00storageq\x04ctorch\nHalfStorage\nq\x05X\x01\x00\x00\x000q\x06X\x03\x00\x00\x00cpuq\x07K\x06tq\x08Q");
        p.extend_from_slice(
            b"K\x00K\x02K\x03\x86q\tK\x03K\x01\x86q\n\x89ccollections\nOrderedDict\nq\x0b)Rq\x0ctq\rRq\x0es}q\x0fb.",
        );
        let root = Machine::default().run(&p).unwrap();
        let mut t = HashMap::new();
        collect(&root, &mut t).unwrap();
        let w = &t["w"];
        assert_eq!(
            (w.dtype, w.shape.clone(), w.stride.clone(), w.storage_numel),
            (DType::F16, vec![2, 3], vec![3, 1], 6)
        );
    }
}
