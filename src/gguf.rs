//! Reads GGUF files. It trusts nothing in them.

use std::collections::HashMap;
use std::fs;
use std::io::{self, BufReader, Read, Take};
use std::path::Path;

use anyhow::{Context, Result, bail, ensure};

use crate::model_file;

pub const MAGIC: &[u8; 4] = b"GGUF";

/// Finds out which kind of model a file of this size has, such as `llama`. Fails unless the file has all
/// that its header promises. It does not read the weights, so it cannot tell that some of them changed.
pub fn check(file: impl Read, size: u64) -> Result<String> {
    let contents = Header::new(BufReader::new(file)).contents()?;
    ensure!(contents.end as u64 <= size, "the file is incomplete");
    contents.architecture.context("no kind of model")
}

/// The whole file, in memory.
pub(crate) struct Gguf {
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
    /// One that only other programs read.
    Other,
}

const BLOCK: usize = 32;

/// A file for other uses can be bigger than the memory of this Mac.
const LARGEST: u64 = 1 << 29;

/// The header of a language model with a large vocabulary has a quarter of this.
const LARGEST_HEADER: u64 = 1 << 26;

/// No name in a header is longer.
const LONGEST_NAME: u64 = 1 << 16;

impl Encoding {
    fn of(kind: u32) -> Self {
        match kind {
            0 => Self::F32,
            1 => Self::F16,
            8 => Self::Q8,
            _ => Self::Other,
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
        let tensors = Header::new(&bytes[..])
            .contents()
            .and_then(|contents| {
                let mut ends = contents.tensors.values().map(|tensor| tensor.end);
                ensure!(ends.all(|end| end <= bytes.len()), "the file is incomplete");
                Ok(contents.tensors)
            })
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
            Encoding::Other => bail!("{name} has an unknown encoding"),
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
            Encoding::Other => unreachable!("`check` did not accept it"),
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

/// What the header says. The file can be shorter.
struct Contents {
    architecture: Option<String>,
    tensors: HashMap<String, Tensor>,
    /// Where the last tensor ends, with the padding after it.
    end: usize,
}

/// The part of the header that is not read yet.
struct Header<R>(Take<R>);

impl<R: Read> Header<R> {
    fn new(file: R) -> Self {
        Self(file.take(LARGEST_HEADER))
    }

    fn contents(mut self) -> Result<Contents> {
        ensure!(&self.bytes()? == MAGIC, "wrong start");
        ensure!((2..=3).contains(&self.u32()?), "unknown version");
        let (tensors, values) = (self.u64()?, self.u64()?);
        let mut architecture = None;
        let mut alignment = 32;
        for _ in 0..values {
            let key = self.text()?;
            match (key.as_str(), self.u32()?) {
                ("general.alignment", 4) => alignment = self.u32()? as usize,
                ("general.architecture", 8) => architecture = Some(self.text()?),
                (_, kind) => self.skip_value(kind)?,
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
            let kind = self.u32()?;
            let (block, block_bytes) = match kind {
                30 => (1, 2), // bf16
                _ => model_file::block(kind).context("unknown encoding")?,
            };
            ensure!(shape[0].is_multiple_of(block), "wrong shape");
            let values = shape
                .iter()
                .try_fold(1usize, |all, size| all.checked_mul(*size));
            let bytes = values.and_then(|values| (values / block).checked_mul(block_bytes));
            let offset = usize::try_from(self.u64()?)?;
            found.push((name, shape, Encoding::of(kind), bytes, offset));
        }
        let data = (LARGEST_HEADER - self.0.limit()) as usize;
        let data = data.next_multiple_of(alignment);
        let mut end = data;
        let tensors = found
            .into_iter()
            .map(|(name, shape, encoding, bytes, offset)| {
                let start = data.checked_add(offset).context("wrong place")?;
                let stop = bytes.and_then(|bytes| start.checked_add(bytes));
                let padded = stop.and_then(|stop| stop.checked_next_multiple_of(alignment));
                end = end.max(padded.context("wrong shape")?);
                let tensor = Tensor {
                    shape,
                    encoding,
                    start,
                    end: stop.context("wrong shape")?,
                };
                Ok((name, tensor))
            });
        let tensors = tensors.collect::<Result<_>>()?;
        Ok(Contents {
            architecture,
            tensors,
            end,
        })
    }

    fn bytes<const N: usize>(&mut self) -> Result<[u8; N]> {
        let mut bytes = [0; N];
        self.0
            .read_exact(&mut bytes)
            .context("the file is incomplete")?;
        Ok(bytes)
    }

    fn u32(&mut self) -> Result<u32> {
        Ok(u32::from_le_bytes(self.bytes()?))
    }

    fn u64(&mut self) -> Result<u64> {
        Ok(u64::from_le_bytes(self.bytes()?))
    }

    fn text(&mut self) -> Result<String> {
        let length = self.u64()?;
        ensure!(length <= LONGEST_NAME, "a name is too long");
        let mut text = vec![0; length as usize];
        self.0
            .read_exact(&mut text)
            .context("the file is incomplete")?;
        Ok(String::from_utf8(text)?)
    }

    fn skip(&mut self, bytes: u64) -> Result<()> {
        let skipped = io::copy(&mut self.0.by_ref().take(bytes), &mut io::sink())?;
        ensure!(skipped == bytes, "the file is incomplete");
        Ok(())
    }

    fn skip_value(&mut self, kind: u32) -> Result<()> {
        let size = match kind {
            0 | 1 | 7 => 1,
            2 | 3 => 2,
            4..=6 => 4,
            10..=12 => 8,
            8 => self.u64()?,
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
        self.skip(size)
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
        bytes.extend(2u64.to_le_bytes());
        bytes.extend(text("general.architecture"));
        bytes.extend(8u32.to_le_bytes());
        bytes.extend(text("test"));
        bytes.extend(text("names"));
        bytes.extend([9u32, 8].iter().flat_map(|kind| kind.to_le_bytes()));
        bytes.extend(1u64.to_le_bytes());
        bytes.extend(text("one"));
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

    #[test]
    fn a_complete_file_says_what_it_is() {
        let check = |bytes: &[u8]| check(bytes, bytes.len() as u64);
        let mut file = file();
        // The padding after the last tensor is a part of the file.
        assert!(check(&file).is_err());
        file.resize(file.len() + 30, 0);
        assert_eq!(check(&file).unwrap(), "test");
        for length in 0..file.len() {
            assert!(check(&file[..length]).is_err(), "{length}");
        }
        // `b` in blocks of 256 values, which it does not have, and in an encoding that nobody knows.
        let name = text("b");
        let found = file.windows(name.len()).position(|bytes| bytes == name);
        let encoding = found.unwrap() + name.len() + 4 + 8;
        assert_eq!(file[encoding], 8);
        for kind in [12, 99] {
            file[encoding] = kind;
            assert!(check(&file).is_err(), "{kind}");
        }
    }

    /// A length in the header can say that the rest takes longer than anybody waits.
    #[test]
    fn an_endless_header_is_an_error() {
        let mut file = b"GGUF".to_vec();
        file.extend(3u32.to_le_bytes());
        file.extend(u64::MAX.to_le_bytes());
        file.extend(u64::MAX.to_le_bytes());
        let endless = file.chain(io::repeat(0));
        assert!(check(endless, u64::MAX).is_err());
    }
}
