//! Reads the tensors of a GGUF file. It trusts nothing in it.

use std::collections::HashMap;
use std::fs;
use std::path::Path;

use anyhow::{Context, Result, bail, ensure};

/// The whole file, in memory.
pub struct Gguf {
    bytes: Vec<u8>,
    tensors: HashMap<String, Tensor>,
}

#[derive(Clone)]
struct Tensor {
    /// The length of a row comes first.
    shape: Vec<usize>,
    encoding: Encoding,
    /// Where it starts and ends in the file.
    start: usize,
    end: usize,
}

#[derive(Clone, Copy)]
enum Encoding {
    F32,
    F16,
    /// 32 bytes with one scale, as an F16 before them.
    Q8,
}

const BLOCK: usize = 32;

/// A file for other uses can be bigger than the memory of this Mac.
const LARGEST: u64 = 1 << 29;

impl Encoding {
    fn bytes(self, values: usize) -> Option<usize> {
        match self {
            Self::F32 => values.checked_mul(4),
            Self::F16 => values.checked_mul(2),
            Self::Q8 => (values / BLOCK).checked_mul(BLOCK + 2),
        }
    }
}

impl Gguf {
    pub fn open(path: &Path) -> Result<Self> {
        let size = fs::metadata(path).context("the file is missing")?.len();
        ensure!(
            size <= LARGEST,
            "the file is too big for this kind of model"
        );
        let bytes = fs::read(path).context("macOS does not let RYM read the file")?;
        let tensors = Header(&bytes)
            .tensors()
            .context("the file is not a usable GGUF model")?;
        Ok(Self { bytes, tensors })
    }

    /// Fails unless there is such a tensor with this shape, where the length of a row comes first, and
    /// all its values are numbers. The network would turn some others into silence.
    pub fn check(&self, name: &str, shape: &[usize]) -> Result<()> {
        let tensor = self.tensors.get(name);
        let tensor = tensor.with_context(|| format!("the model has no {name}"))?;
        ensure!(tensor.shape == shape, "{name} has the wrong size");
        let bytes = &self.bytes[tensor.start..tensor.end];
        let halves = |bytes: &[[u8; 2]]| bytes.iter().all(|bytes| half(*bytes).is_finite());
        let is_good = match tensor.encoding {
            Encoding::F32 => {
                let mut values = bytes.as_chunks().0.iter();
                values.all(|bytes| f32::from_le_bytes(*bytes).is_finite())
            }
            Encoding::F16 => halves(bytes.as_chunks().0),
            Encoding::Q8 => {
                let mut blocks = bytes.as_chunks::<{ BLOCK + 2 }>().0.iter();
                blocks.all(|block| half([block[0], block[1]]).is_finite())
            }
        };
        ensure!(is_good, "{name} is damaged");
        Ok(())
    }

    /// The values of a tensor that `check` accepted.
    pub fn read(&self, name: &str) -> Vec<f32> {
        let mut values = Vec::new();
        self.read_into(name, &mut values);
        values
    }

    pub fn read_into(&self, name: &str, values: &mut Vec<f32>) {
        let tensor = &self.tensors[name];
        let bytes = &self.bytes[tensor.start..tensor.end];
        values.clear();
        match tensor.encoding {
            Encoding::F32 => {
                let (bytes, _) = bytes.as_chunks();
                values.extend(bytes.iter().map(|bytes| f32::from_le_bytes(*bytes)));
            }
            Encoding::F16 => {
                let (bytes, _) = bytes.as_chunks();
                values.extend(bytes.iter().map(|bytes| half(*bytes)));
            }
            Encoding::Q8 => {
                let (blocks, _) = bytes.as_chunks::<{ BLOCK + 2 }>();
                values.resize(blocks.len() * BLOCK, 0.0);
                let (rows, _) = values.as_chunks_mut::<BLOCK>();
                for (values, block) in rows.iter_mut().zip(blocks) {
                    let scale = half([block[0], block[1]]);
                    for (value, byte) in values.iter_mut().zip(&block[2..]) {
                        *value = f32::from(*byte as i8) * scale;
                    }
                }
            }
        }
    }
}

fn half(bytes: [u8; 2]) -> f32 {
    let bits = u32::from(u16::from_le_bytes(bytes));
    let sign = (bits & 0x8000) << 16;
    let size = match (bits >> 10 & 0x1f, bits & 0x3ff) {
        (0, fraction) => fraction as f32 / (1 << 24) as f32,
        (0x1f, fraction) => f32::from_bits(0x7f80_0000 | fraction << 13),
        (exponent, fraction) => f32::from_bits((exponent + 112) << 23 | fraction << 13),
    };
    f32::from_bits(size.to_bits() | sign)
}

/// The part of the file that is not read yet.
struct Header<'a>(&'a [u8]);

impl<'a> Header<'a> {
    fn tensors(mut self) -> Result<HashMap<String, Tensor>> {
        let length = self.0.len();
        ensure!(self.take(4)? == b"GGUF", "wrong start");
        ensure!((2..=3).contains(&self.u32()?), "unknown version");
        let (tensors, values) = (self.u64()?, self.u64()?);
        let mut alignment = 32;
        for _ in 0..values {
            let key = self.text()?;
            let kind = self.u32()?;
            if key == "general.alignment" && kind == 4 {
                alignment = self.u32()? as usize;
            } else {
                self.skip_value(kind)?;
            }
        }
        ensure!(alignment.is_power_of_two(), "wrong alignment");
        let mut found = Vec::new();
        for _ in 0..tensors {
            let name = self.text()?;
            let dimensions = self.u32()?;
            ensure!((1..=4).contains(&dimensions), "wrong shape");
            let shape = (0..dimensions).map(|_| Ok(usize::try_from(self.u64()?)?));
            let shape: Vec<usize> = shape.collect::<Result<_>>()?;
            let encoding = match self.u32()? {
                0 => Encoding::F32,
                1 => Encoding::F16,
                8 if shape[0].is_multiple_of(BLOCK) => Encoding::Q8,
                other => bail!("unknown encoding {other}"),
            };
            found.push((name, shape, encoding, usize::try_from(self.u64()?)?));
        }
        let data = (length - self.0.len()).next_multiple_of(alignment);
        let tensors = found.into_iter().map(|(name, shape, encoding, offset)| {
            let values = shape
                .iter()
                .try_fold(1usize, |all, size| all.checked_mul(*size));
            let bytes = values.and_then(|values| encoding.bytes(values));
            let start = data.checked_add(offset);
            let end = start
                .zip(bytes)
                .and_then(|(start, bytes)| start.checked_add(bytes));
            let end = end.filter(|end| *end <= length);
            let (start, end) = start.zip(end).context("the file is incomplete")?;
            let tensor = Tensor {
                shape,
                encoding,
                start,
                end,
            };
            Ok((name, tensor))
        });
        tensors.collect()
    }

    fn take(&mut self, bytes: usize) -> Result<&'a [u8]> {
        let (taken, rest) = self
            .0
            .split_at_checked(bytes)
            .context("the file is incomplete")?;
        self.0 = rest;
        Ok(taken)
    }

    fn u32(&mut self) -> Result<u32> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into()?))
    }

    fn u64(&mut self) -> Result<u64> {
        Ok(u64::from_le_bytes(self.take(8)?.try_into()?))
    }

    fn text(&mut self) -> Result<String> {
        let length = usize::try_from(self.u64()?)?;
        Ok(std::str::from_utf8(self.take(length)?)?.into())
    }

    fn skip_value(&mut self, kind: u32) -> Result<()> {
        let size = match kind {
            0 | 1 | 7 => 1,
            2 | 3 => 2,
            4..=6 => 4,
            10..=12 => 8,
            8 => return self.text().map(drop),
            9 => {
                let kind = self.u32()?;
                ensure!(kind != 9, "a list in a list");
                for _ in 0..self.u64()? {
                    self.skip_value(kind)?;
                }
                return Ok(());
            }
            _ => bail!("unknown value"),
        };
        self.take(size).map(drop)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(value: &str) -> Vec<u8> {
        [&(value.len() as u64).to_le_bytes()[..], value.as_bytes()].concat()
    }

    /// Two tensors: `a` has the F32 values 1 and 2, and `b` is one block of Q8 with the scale 0.5.
    fn file() -> Vec<u8> {
        let mut bytes = b"GGUF".to_vec();
        bytes.extend(3u32.to_le_bytes());
        bytes.extend(2u64.to_le_bytes());
        bytes.extend(1u64.to_le_bytes());
        bytes.extend(text("general.name"));
        bytes.extend(8u32.to_le_bytes());
        bytes.extend(text("test"));
        for (name, length, encoding, offset) in [("a", 2u64, 0u32, 0u64), ("b", 32, 8, 32)] {
            bytes.extend(text(name));
            bytes.extend(1u32.to_le_bytes());
            bytes.extend(length.to_le_bytes());
            bytes.extend(encoding.to_le_bytes());
            bytes.extend(offset.to_le_bytes());
        }
        bytes.resize(bytes.len().next_multiple_of(32), 0);
        bytes.extend([1f32, 2.0].iter().flat_map(|value| value.to_le_bytes()));
        bytes.resize(bytes.len().next_multiple_of(32), 0);
        bytes.extend([0x00, 0x38]);
        bytes.extend((0..32).map(|value: i8| (value - 16) as u8));
        bytes
    }

    fn open(name: &str, bytes: &[u8]) -> Result<Gguf> {
        let path = std::env::temp_dir().join(format!("rym-gguf-{name}-{}", std::process::id()));
        fs::write(&path, bytes).unwrap();
        let file = Gguf::open(&path);
        fs::remove_file(path).unwrap();
        file
    }

    #[test]
    fn reads_both_encodings() {
        let file = open("good", &file()).unwrap();
        file.check("a", &[2]).unwrap();
        assert_eq!(file.read("a"), [1.0, 2.0]);
        let expected: Vec<f32> = (-16..16).map(|value| value as f32 / 2.0).collect();
        assert_eq!(file.read("b"), expected);
        assert!(file.check("a", &[3]).is_err());
        assert!(file.check("c", &[2]).is_err());
    }

    #[test]
    fn a_weight_that_is_no_number_is_an_error() {
        let good = file();
        // `a` begins 32 bytes before `b`, which has 34.
        let (a, b) = (good.len() - 66, good.len() - 34);
        for (at, bytes, bad) in [(a, &f32::NAN.to_le_bytes()[..], "a"), (b, &[0, 0x7c], "b")] {
            let mut file = good.clone();
            file[at..at + bytes.len()].copy_from_slice(bytes);
            let file = open("weight", &file).unwrap();
            assert_eq!(file.check("a", &[2]).is_err(), bad == "a");
            assert_eq!(file.check("b", &[32]).is_err(), bad == "b");
        }
    }

    #[test]
    fn a_half_is_the_same_number() {
        let half = |bits: u16| half(bits.to_le_bytes());
        assert_eq!(half(0x3c00), 1.0);
        assert_eq!(half(0xc000), -2.0);
        assert_eq!(half(0x0001), 2f32.powi(-24));
        assert_eq!(half(0x7c00), f32::INFINITY);
        assert_eq!(half(0x8000).to_bits(), (-0f32).to_bits());
    }

    #[test]
    fn a_damaged_file_is_an_error_and_no_crash() {
        let good = file();
        for length in 0..good.len() {
            assert!(open("short", &good[..length]).is_err(), "{length}");
        }
        // Any byte of the header can be wrong. The file may still be usable then.
        for index in 0..good.len() - 96 {
            for value in [0, 0x7f, 0xff] {
                let mut bad = good.clone();
                bad[index] = value;
                if let Ok(file) = open("bad", &bad) {
                    file.tensors.keys().for_each(|name| drop(file.read(name)));
                }
            }
        }
    }
}
