//! Bounded big-endian NBT, the encoding Java Edition uses for files.

use std::{
    collections::BTreeMap,
    io::{Read, Write},
};

use crate::SchematicError;

/// Largest decompressed schematic accepted.
const MAX_BYTES: u64 = 256 << 20;
const MAX_DEPTH: usize = 128;

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Value {
    Byte(i8),
    Short(i16),
    Int(i32),
    Long(i64),
    Float(f32),
    Double(f64),
    Bytes(Vec<u8>),
    String(String),
    List(Vec<Value>),
    Compound(Compound),
    Ints(Vec<i32>),
    Longs(Vec<i64>),
}

impl Value {
    pub(crate) fn is_compound(&self) -> bool {
        matches!(self, Self::Compound(_))
    }

    fn tag(&self) -> u8 {
        match self {
            Self::Byte(_) => 1,
            Self::Short(_) => 2,
            Self::Int(_) => 3,
            Self::Long(_) => 4,
            Self::Float(_) => 5,
            Self::Double(_) => 6,
            Self::Bytes(_) => 7,
            Self::String(_) => 8,
            Self::List(_) => 9,
            Self::Compound(_) => 10,
            Self::Ints(_) => 11,
            Self::Longs(_) => 12,
        }
    }

    pub(crate) fn integer(&self) -> Option<i64> {
        match self {
            Self::Byte(value) => Some(i64::from(*value)),
            Self::Short(value) => Some(i64::from(*value)),
            Self::Int(value) => Some(i64::from(*value)),
            Self::Long(value) => Some(*value),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Compound(BTreeMap<String, Value>);

impl Compound {
    pub(crate) fn get(&self, key: &str) -> Option<&Value> {
        self.0.get(key)
    }

    pub(crate) fn insert(&mut self, key: &str, value: Value) {
        self.0.insert(key.to_owned(), value);
    }

    pub(crate) fn iter(&self) -> impl Iterator<Item = (&str, &Value)> {
        self.0.iter().map(|(key, value)| (key.as_str(), value))
    }

    pub(crate) fn integer(&self, key: &str) -> Option<i64> {
        self.get(key)?.integer()
    }

    pub(crate) fn string(&self, key: &str) -> Option<&str> {
        match self.get(key)? {
            Value::String(value) => Some(value),
            _ => None,
        }
    }

    pub(crate) fn compound(&self, key: &str) -> Option<&Self> {
        match self.get(key)? {
            Value::Compound(value) => Some(value),
            _ => None,
        }
    }

    pub(crate) fn list(&self, key: &str) -> Option<&[Value]> {
        match self.get(key)? {
            Value::List(value) => Some(value),
            _ => None,
        }
    }

    pub(crate) fn bytes(&self, key: &str) -> Option<&[u8]> {
        match self.get(key)? {
            Value::Bytes(value) => Some(value),
            _ => None,
        }
    }

    pub(crate) fn longs(&self, key: &str) -> Option<&[i64]> {
        match self.get(key)? {
            Value::Longs(value) => Some(value),
            _ => None,
        }
    }

    pub(crate) fn ints(&self, key: &str) -> Option<&[i32]> {
        match self.get(key)? {
            Value::Ints(value) => Some(value),
            _ => None,
        }
    }
}

/// Reads a gzipped NBT file's root compound, dropping its name.
pub(crate) fn read_gzip(bytes: &[u8]) -> Result<Compound, SchematicError> {
    let mut data = Vec::new();
    flate2::read::GzDecoder::new(bytes)
        .take(MAX_BYTES + 1)
        .read_to_end(&mut data)?;
    if data.len() as u64 > MAX_BYTES {
        return Err(SchematicError::TooManyBytes(MAX_BYTES));
    }
    let mut reader = Reader { data: &data };
    if reader.byte()? != 10 {
        return Err(SchematicError::Nbt("the root is not a compound"));
    }
    reader.string()?;
    reader.compound(0)
}

/// Writes `root` as gzipped NBT with an empty root name.
pub(crate) fn write_gzip(root: &Compound) -> Result<Vec<u8>, SchematicError> {
    let mut data = vec![10, 0, 0];
    write_compound(&mut data, root);
    let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    encoder.write_all(&data)?;
    Ok(encoder.finish()?)
}

struct Reader<'a> {
    data: &'a [u8],
}

impl<'a> Reader<'a> {
    fn take(&mut self, count: usize) -> Result<&'a [u8], SchematicError> {
        let (head, tail) = self
            .data
            .split_at_checked(count)
            .ok_or(SchematicError::Nbt("unexpected end of data"))?;
        self.data = tail;
        Ok(head)
    }

    fn array<const N: usize>(&mut self) -> Result<[u8; N], SchematicError> {
        Ok(self.take(N)?.try_into().expect("take returns N bytes"))
    }

    fn byte(&mut self) -> Result<u8, SchematicError> {
        Ok(self.array::<1>()?[0])
    }

    /// A non-negative element count whose elements of `width` bytes are all present.
    fn length(&mut self, width: usize) -> Result<usize, SchematicError> {
        let count = usize::try_from(i32::from_be_bytes(self.array()?))
            .map_err(|_| SchematicError::Nbt("negative length"))?;
        if count
            .checked_mul(width)
            .is_none_or(|bytes| bytes > self.data.len())
        {
            return Err(SchematicError::Nbt("length exceeds the data"));
        }
        Ok(count)
    }

    /// Java writes modified UTF-8; its surrogate and NUL forms, which no block state uses, are
    /// replaced rather than rejected.
    fn string(&mut self) -> Result<String, SchematicError> {
        let length = usize::from(u16::from_be_bytes(self.array()?));
        Ok(String::from_utf8_lossy(self.take(length)?).into_owned())
    }

    fn compound(&mut self, depth: usize) -> Result<Compound, SchematicError> {
        let mut out = Compound::default();
        loop {
            let tag = self.byte()?;
            if tag == 0 {
                return Ok(out);
            }
            let name = self.string()?;
            let value = self.value(tag, depth + 1)?;
            out.0.insert(name, value);
        }
    }

    fn value(&mut self, tag: u8, depth: usize) -> Result<Value, SchematicError> {
        if depth > MAX_DEPTH {
            return Err(SchematicError::Nbt("nested too deeply"));
        }
        Ok(match tag {
            1 => Value::Byte(i8::from_be_bytes(self.array()?)),
            2 => Value::Short(i16::from_be_bytes(self.array()?)),
            3 => Value::Int(i32::from_be_bytes(self.array()?)),
            4 => Value::Long(i64::from_be_bytes(self.array()?)),
            5 => Value::Float(f32::from_be_bytes(self.array()?)),
            6 => Value::Double(f64::from_be_bytes(self.array()?)),
            7 => {
                let count = self.length(1)?;
                Value::Bytes(self.take(count)?.to_vec())
            }
            8 => Value::String(self.string()?),
            9 => {
                let tag = self.byte()?;
                // Every element takes at least one byte, except in lists of the end tag.
                let count = self.length(usize::from(tag != 0))?;
                if tag == 0 {
                    Value::List(Vec::new())
                } else {
                    Value::List(
                        (0..count)
                            .map(|_| self.value(tag, depth + 1))
                            .collect::<Result<_, _>>()?,
                    )
                }
            }
            10 => Value::Compound(self.compound(depth)?),
            11 => {
                let count = self.length(4)?;
                let (values, _) = self.take(count * 4)?.as_chunks::<4>();
                Value::Ints(
                    values
                        .iter()
                        .map(|bytes| i32::from_be_bytes(*bytes))
                        .collect(),
                )
            }
            12 => {
                let count = self.length(8)?;
                let (values, _) = self.take(count * 8)?.as_chunks::<8>();
                Value::Longs(
                    values
                        .iter()
                        .map(|bytes| i64::from_be_bytes(*bytes))
                        .collect(),
                )
            }
            _ => return Err(SchematicError::Nbt("unknown tag")),
        })
    }
}

/// Writes at most the 65,535 bytes the format allows, cut at a character boundary.
fn write_string(out: &mut Vec<u8>, value: &str) {
    let value = &value[..value.floor_char_boundary(usize::from(u16::MAX))];
    out.extend((value.len() as u16).to_be_bytes());
    out.extend(value.as_bytes());
}

fn write_length(out: &mut Vec<u8>, count: usize) {
    let count = i32::try_from(count).expect("schematic volume bounds every array");
    out.extend(count.to_be_bytes());
}

fn write_compound(out: &mut Vec<u8>, value: &Compound) {
    for (name, value) in value.iter() {
        out.push(value.tag());
        write_string(out, name);
        write_value(out, value);
    }
    out.push(0);
}

fn write_value(out: &mut Vec<u8>, value: &Value) {
    match value {
        Value::Byte(value) => out.extend(value.to_be_bytes()),
        Value::Short(value) => out.extend(value.to_be_bytes()),
        Value::Int(value) => out.extend(value.to_be_bytes()),
        Value::Long(value) => out.extend(value.to_be_bytes()),
        Value::Float(value) => out.extend(value.to_be_bytes()),
        Value::Double(value) => out.extend(value.to_be_bytes()),
        Value::Bytes(value) => {
            write_length(out, value.len());
            out.extend(value);
        }
        Value::String(value) => write_string(out, value),
        Value::List(values) => {
            out.push(values.first().map_or(0, Value::tag));
            write_length(out, values.len());
            for value in values {
                write_value(out, value);
            }
        }
        Value::Compound(value) => write_compound(out, value),
        Value::Ints(values) => {
            write_length(out, values.len());
            out.extend(values.iter().flat_map(|value| value.to_be_bytes()));
        }
        Value::Longs(values) => {
            write_length(out, values.len());
            out.extend(values.iter().flat_map(|value| value.to_be_bytes()));
        }
    }
}
