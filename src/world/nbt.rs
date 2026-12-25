//! Small helpers over [`nbtx::Value`].

use super::block::{BlockRef, StateValue, States};
use anyhow::{Context, Result, bail};
pub use nbtx::Value;
use std::collections::HashMap;
use std::io::{Cursor, Read};

pub type Compound = HashMap<String, Value>;

/// Upper bound for any decompressed NBT document we accept from disk.
pub const MAX_NBT: u64 = 512 << 20;

pub trait ValueExt {
    fn get(&self, key: &str) -> Option<&Value>;
    fn int(&self) -> Option<i64>;
    fn num(&self) -> Option<f64>;
    fn text(&self) -> Option<&str>;
    fn list(&self) -> Option<&[Value]>;
    fn map(&self) -> Option<&Compound>;
    fn longs(&self) -> Option<Vec<i64>>;
    fn raw_bytes(&self) -> Option<Vec<u8>>;
    fn int_at(&self, key: &str) -> Option<i64> {
        self.get(key)?.int()
    }
    fn text_at(&self, key: &str) -> Option<&str> {
        self.get(key)?.text()
    }
}

impl ValueExt for Value {
    fn get(&self, key: &str) -> Option<&Value> {
        self.map()?.get(key)
    }
    fn int(&self) -> Option<i64> {
        Some(match self {
            Value::Byte(v) => i64::from(*v),
            Value::Short(v) => i64::from(*v),
            Value::Int(v) => i64::from(*v),
            Value::Long(v) => *v,
            _ => return None,
        })
    }
    fn num(&self) -> Option<f64> {
        Some(match self {
            Value::Float(v) => f64::from(*v),
            Value::Double(v) => *v,
            v => v.int()? as f64,
        })
    }
    fn text(&self) -> Option<&str> {
        if let Value::String(s) = self { Some(s) } else { None }
    }
    fn list(&self) -> Option<&[Value]> {
        if let Value::List(l) = self { Some(l) } else { None }
    }
    fn map(&self) -> Option<&Compound> {
        if let Value::Compound(m) = self { Some(m) } else { None }
    }
    // Some third-party tools write arrays as plain lists, so both forms are accepted.
    fn longs(&self) -> Option<Vec<i64>> {
        match self {
            Value::LongArray(v) => Some(v.clone()),
            Value::List(l) => l.iter().map(|v| v.int()).collect(),
            _ => None,
        }
    }
    fn raw_bytes(&self) -> Option<Vec<u8>> {
        match self {
            Value::ByteArray(v) => Some(v.clone()),
            Value::List(l) => l.iter().map(|v| v.int().map(|v| v as u8)).collect(),
            _ => None,
        }
    }
}

pub fn compound<const N: usize>(items: [(&str, Value); N]) -> Value {
    Value::Compound(items.into_iter().map(|(k, v)| (k.to_string(), v)).collect())
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Endian {
    Little,
    Big,
    /// Little endian with varint lengths and integers.
    Network,
}

const MAX_DEPTH: u32 = 512;

// nbtx's own serializer turns int/long arrays into lists, which other tools reject and which would
// silently change files we rewrite, so the wire format is handled here over nbtx's `Value`.
struct Reader<'a, 'b> {
    cur: &'a mut Cursor<&'b [u8]>,
    endian: Endian,
}

impl Reader<'_, '_> {
    fn bytes<const N: usize>(&mut self) -> Result<[u8; N]> {
        let mut b = [0; N];
        self.cur.read_exact(&mut b)?;
        if self.endian == Endian::Big {
            b.reverse();
        }
        Ok(b)
    }
    fn varint(&mut self) -> Result<u64> {
        let mut v = 0u64;
        for shift in (0..70).step_by(7) {
            let [b] = self.bytes()?;
            v |= u64::from(b & 0x7f).wrapping_shl(shift);
            if b & 0x80 == 0 {
                return Ok(v);
            }
        }
        bail!("NBT varint is too long")
    }
    fn zigzag(&mut self) -> Result<i64> {
        let v = self.varint()?;
        Ok((v >> 1) as i64 ^ -((v & 1) as i64))
    }
    fn i32(&mut self) -> Result<i32> {
        if self.endian == Endian::Network { Ok(self.zigzag()? as i32) } else { Ok(i32::from_le_bytes(self.bytes()?)) }
    }
    fn i64(&mut self) -> Result<i64> {
        if self.endian == Endian::Network { self.zigzag() } else { Ok(i64::from_le_bytes(self.bytes()?)) }
    }
    fn remaining(&self) -> usize {
        self.cur.get_ref().len().saturating_sub(self.cur.position() as usize)
    }
    /// A length that the remaining input can actually hold at `min` bytes per element.
    fn len(&mut self, min: usize) -> Result<usize> {
        let n = self.i32()?;
        let n = usize::try_from(n).map_err(|_| anyhow::anyhow!("negative NBT length"))?;
        if n.saturating_mul(min) > self.remaining() {
            bail!("NBT length {n} exceeds the remaining data");
        }
        Ok(n)
    }
    fn string(&mut self) -> Result<String> {
        let n = if self.endian == Endian::Network { self.varint()? as usize } else { u16::from_le_bytes(self.bytes()?).into() };
        if n > self.remaining() {
            bail!("NBT string is truncated");
        }
        let mut b = vec![0; n];
        self.cur.read_exact(&mut b)?;
        Ok(String::from_utf8_lossy(&b).into_owned())
    }
    fn value(&mut self, tag: u8, depth: u32) -> Result<Value> {
        if depth > MAX_DEPTH {
            bail!("NBT is nested too deeply");
        }
        Ok(match tag {
            1 => Value::Byte(self.bytes::<1>()?[0] as i8),
            2 => Value::Short(i16::from_le_bytes(self.bytes()?)),
            3 => Value::Int(self.i32()?),
            4 => Value::Long(self.i64()?),
            5 => Value::Float(f32::from_le_bytes(self.bytes()?)),
            6 => Value::Double(f64::from_le_bytes(self.bytes()?)),
            7 => {
                let mut b = vec![0; self.len(1)?];
                self.cur.read_exact(&mut b)?;
                Value::ByteArray(b)
            }
            8 => Value::String(self.string()?),
            9 => {
                let [tag] = self.bytes()?;
                let n = self.len(usize::from(tag != 0))?;
                if tag == 0 {
                    return Ok(Value::List(vec![]));
                }
                Value::List((0..n).map(|_| self.value(tag, depth + 1)).collect::<Result<_>>()?)
            }
            10 => {
                let mut m = Compound::new();
                loop {
                    let [tag] = self.bytes()?;
                    if tag == 0 {
                        break;
                    }
                    let name = self.string()?;
                    m.insert(name, self.value(tag, depth + 1)?);
                }
                Value::Compound(m)
            }
            11 => {
                let n = self.len(1)?;
                Value::IntArray((0..n).map(|_| self.i32()).collect::<Result<_>>()?)
            }
            12 => {
                let n = self.len(1)?;
                Value::LongArray((0..n).map(|_| self.i64()).collect::<Result<_>>()?)
            }
            t => bail!("unknown NBT tag {t}"),
        })
    }
}

pub fn read(cur: &mut Cursor<&[u8]>, endian: Endian) -> Result<Value> {
    let mut r = Reader { cur, endian };
    let [tag] = r.bytes()?;
    if !matches!(tag, 9 | 10) {
        bail!("NBT root must be a compound or list, found tag {tag}");
    }
    r.string()?;
    r.value(tag, 0)
}
pub fn read_le(cur: &mut Cursor<&[u8]>) -> Result<Value> {
    read(cur, Endian::Little)
}
pub fn read_net(cur: &mut Cursor<&[u8]>) -> Result<Value> {
    read(cur, Endian::Network)
}

struct Writer {
    out: Vec<u8>,
    endian: Endian,
}

impl Writer {
    fn bytes<const N: usize>(&mut self, mut b: [u8; N]) {
        if self.endian == Endian::Big {
            b.reverse();
        }
        self.out.extend(b);
    }
    fn varint(&mut self, mut v: u64) {
        while v >= 0x80 {
            self.out.push(v as u8 | 0x80);
            v >>= 7;
        }
        self.out.push(v as u8);
    }
    fn i32(&mut self, v: i32) {
        if self.endian == Endian::Network { self.varint(u64::from(((v << 1) ^ (v >> 31)) as u32)) } else { self.bytes(v.to_le_bytes()) }
    }
    fn i64(&mut self, v: i64) {
        if self.endian == Endian::Network { self.varint(((v << 1) ^ (v >> 63)) as u64) } else { self.bytes(v.to_le_bytes()) }
    }
    fn string(&mut self, s: &str) -> Result<()> {
        if self.endian == Endian::Network {
            self.varint(s.len() as u64);
        } else {
            let n = u16::try_from(s.len()).map_err(|_| anyhow::anyhow!("NBT string is longer than 65535 bytes"))?;
            self.bytes(n.to_le_bytes());
        }
        self.out.extend(s.as_bytes());
        Ok(())
    }
    fn value(&mut self, v: &Value) -> Result<()> {
        match v {
            Value::Byte(v) => self.out.push(*v as u8),
            Value::Short(v) => self.bytes(v.to_le_bytes()),
            Value::Int(v) => self.i32(*v),
            Value::Long(v) => self.i64(*v),
            Value::Float(v) => self.bytes(v.to_le_bytes()),
            Value::Double(v) => self.bytes(v.to_le_bytes()),
            Value::ByteArray(b) => {
                self.i32(b.len() as i32);
                self.out.extend(b);
            }
            Value::String(s) => self.string(s)?,
            Value::List(l) => {
                let tag = l.first().map_or(0, |v| v.discriminant());
                if l.iter().any(|v| v.discriminant() != tag) {
                    bail!("NBT lists must hold one type");
                }
                self.out.push(tag);
                self.i32(l.len() as i32);
                l.iter().try_for_each(|v| self.value(v))?;
            }
            Value::Compound(m) => {
                let mut keys: Vec<_> = m.iter().collect();
                keys.sort_by_key(|(k, _)| *k); // reproducible output
                for (k, v) in keys {
                    self.out.push(v.discriminant());
                    self.string(k)?;
                    self.value(v)?;
                }
                self.out.push(0);
            }
            Value::IntArray(a) => {
                self.i32(a.len() as i32);
                a.iter().for_each(|v| self.i32(*v));
            }
            Value::LongArray(a) => {
                self.i32(a.len() as i32);
                a.iter().for_each(|v| self.i64(*v));
            }
        }
        Ok(())
    }
}

pub fn write(v: &Value, endian: Endian) -> Result<Vec<u8>> {
    let mut w = Writer { out: vec![v.discriminant()], endian };
    w.string("")?;
    w.value(v)?;
    Ok(w.out)
}
pub fn write_le(v: &Value) -> Result<Vec<u8>> {
    write(v, Endian::Little)
}

/// Reads a big-endian Java document, gzipped or not.
pub fn read_java(bytes: &[u8]) -> Result<Value> {
    let mut raw = Vec::new();
    if bytes.starts_with(&[0x1f, 0x8b]) {
        flate2::read::GzDecoder::new(bytes).take(MAX_NBT + 1).read_to_end(&mut raw).context("gzip")?;
        if raw.len() as u64 > MAX_NBT {
            bail!("NBT document is larger than {} MiB", MAX_NBT >> 20);
        }
    } else {
        raw = bytes.to_vec();
    }
    read(&mut Cursor::new(raw.as_slice()), Endian::Big)
}

pub fn write_java_gz(v: &Value) -> Result<Vec<u8>> {
    use std::io::Write;
    let raw = write(v, Endian::Big)?;
    let mut enc = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    enc.write_all(&raw)?;
    Ok(enc.finish()?)
}

/// Parses a Bedrock `{name, states, version}` palette entry.
pub fn block_from_nbt(v: &Value) -> Option<BlockRef> {
    let name = v.text_at("name")?.to_string();
    let mut states = States::new();
    if let Some(map) = v.get("states").and_then(|s| s.map()) {
        for (k, v) in map {
            let v = match v {
                Value::Byte(b) => StateValue::Byte(*b),
                Value::Int(i) => StateValue::Int(*i),
                Value::String(s) => StateValue::String(s.clone()),
                _ => continue,
            };
            states.insert(k.clone(), v);
        }
    }
    Some(BlockRef { name, states })
}

/// Block-state version written to disk (1.26.60.0).
pub const STATE_VERSION: i32 = (1 << 24) | (26 << 16) | (60 << 8);

pub fn block_to_nbt(b: &BlockRef) -> Value {
    let states = b
        .states
        .iter()
        .map(|(k, v)| {
            let v = match v {
                StateValue::Byte(b) => Value::Byte(*b),
                StateValue::Int(i) => Value::Int(*i),
                StateValue::String(s) => Value::String(s.clone()),
            };
            (k.clone(), v)
        })
        .collect();
    compound([
        ("name", Value::String(b.name.clone())),
        ("states", Value::Compound(states)),
        ("version", Value::Int(STATE_VERSION)),
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_types_all_endians() {
        let v = compound([
            ("b", Value::Byte(-3)),
            ("s", Value::Short(-300)),
            ("i", Value::Int(i32::MIN)),
            ("l", Value::Long(i64::MIN + 1)),
            ("f", Value::Float(1.5)),
            ("d", Value::Double(-2.25)),
            ("str", Value::String("héllo".into())),
            ("ba", Value::ByteArray(vec![1, 255])),
            ("ia", Value::IntArray(vec![-1, 7])),
            ("la", Value::LongArray(vec![-1, i64::MAX])),
            ("list", Value::List(vec![compound([("x", Value::Int(1))])])),
            ("empty", Value::List(vec![])),
        ]);
        for e in [Endian::Little, Endian::Big, Endian::Network] {
            let bytes = write(&v, e).unwrap();
            let back = read(&mut Cursor::new(&bytes), e).unwrap();
            assert_eq!(write(&back, e).unwrap(), bytes);
            assert!(matches!(back.get("la"), Some(Value::LongArray(a)) if a == &[-1, i64::MAX]));
        }
    }

    #[test]
    fn hostile_input_is_rejected() {
        // A list claiming two billion entries.
        assert!(read_le(&mut Cursor::new(&[9, 0, 0, 3, 0xff, 0xff, 0xff, 0x7f])).is_err());
        let deep: Vec<u8> = [9, 0, 0].into_iter().chain([9, 1, 0, 0, 0].repeat(5000)).collect();
        assert!(read_le(&mut Cursor::new(&deep)).is_err());
    }
}
