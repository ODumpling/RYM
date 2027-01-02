//! Checks a whisper.cpp model file before whisper.cpp reads it.
//!
//! whisper.cpp trusts its input. A cut-off or damaged file can end the process, hang it, or load
//! without an error and then give wrong text.

use std::io::{BufReader, Read, Seek, SeekFrom};

use anyhow::{Context, Result, ensure};

use crate::gguf;

const MAGIC: u32 = 0x67676d6c; // "ggml"

/// The encoder sizes that whisper.cpp knows.
const AUDIO_LAYERS: [u32; 5] = [4, 6, 12, 24, 32];

struct Encoding {
    /// How the file header names it.
    file: u32,
    /// How each tensor names it.
    tensor: u32,
    block: u64,
    block_bytes: u64,
}

const fn encoding(file: u32, tensor: u32, block: u64, block_bytes: u64) -> Encoding {
    Encoding {
        file,
        tensor,
        block,
        block_bytes,
    }
}

const ENCODINGS: [Encoding; 12] = [
    encoding(0, 0, 1, 4),       // f32
    encoding(1, 1, 1, 2),       // f16
    encoding(2, 2, 32, 18),     // q4_0
    encoding(3, 3, 32, 20),     // q4_1
    encoding(7, 8, 32, 34),     // q8_0
    encoding(8, 6, 32, 22),     // q5_0
    encoding(9, 7, 32, 24),     // q5_1
    encoding(10, 10, 256, 84),  // q2_k
    encoding(11, 11, 256, 110), // q3_k
    encoding(12, 12, 256, 144), // q4_k
    encoding(13, 13, 256, 176), // q5_k
    encoding(14, 14, 256, 210), // q6_k
];

/// How many values a block of a tensor has in this encoding of ggml, and how many bytes.
pub fn block(tensor: u32) -> Option<(usize, usize)> {
    let known = ENCODINGS.iter().find(|known| known.tensor == tensor)?;
    Some((known.block as usize, known.block_bytes as usize))
}

/// Fails unless the file has every part that its header promises, and nothing after them. It does
/// not read the weights, so it cannot tell that some of them changed.
pub fn check(file: impl Read + Seek) -> Result<()> {
    let mut file = BufReader::new(file);
    let size = file.seek(SeekFrom::End(0))?;
    file.rewind()?;
    let mut file = Reader(file);
    let magic = file.u32().ok();
    ensure!(
        magic != Some(u32::from_le_bytes(*gguf::MAGIC)),
        "the file is a GGUF model, and this needs a whisper.cpp model"
    );
    ensure!(magic == Some(MAGIC), "the file is not a whisper.cpp model");
    file.model(size)
        .context("the file is incomplete, damaged or not supported")
}

struct Reader<R>(BufReader<R>);

impl<R: Read + Seek> Reader<R> {
    fn model(&mut self, size: u64) -> Result<()> {
        let [vocab, audio_ctx, audio_state, audio_heads, audio_layers] = self.u32s()?;
        let [
            text_ctx,
            text_state,
            text_heads,
            text_layers,
            mels,
            encoding,
        ] = self.u32s()?;
        ensure!(encoding <= i32::MAX as u32, "unknown kind of model");
        let encoding = encoding % 1000; // the rest is the version of the quantization
        ensure!(
            (51_864..=51_866).contains(&vocab)
                && audio_ctx == 1500
                && AUDIO_LAYERS.contains(&audio_layers)
                && text_ctx == 448
                && (1..=32).contains(&text_layers)
                && audio_state == text_state
                && audio_heads == text_heads
                && u64::from(audio_heads) * 64 == u64::from(audio_state)
                && [80, 128].contains(&mels)
                && ENCODINGS.iter().any(|known| {
                    known.file == encoding && u64::from(audio_state).is_multiple_of(known.block)
                }),
            "unknown kind of model"
        );

        ensure!(self.u32s()? == [mels, 201], "wrong mel filters");
        for _ in 0..mels * 201 {
            let weight = f32::from_bits(self.u32()?);
            ensure!((0.0..=1.0).contains(&weight), "wrong mel filters");
        }

        let words = self.u32()?;
        ensure!(words <= vocab, "too many words");
        for _ in 0..words {
            let length = self.u32()?;
            ensure!(length <= 1024, "a word is too long");
            self.0.seek_relative(length.into())?;
        }

        for _ in 0..11 + 15 * audio_layers + 24 * text_layers {
            self.tensor(encoding, [text_state, vocab])?;
        }
        ensure!(self.0.stream_position()? == size, "wrong length");
        Ok(())
    }

    fn tensor(&mut self, encoding: u32, embedding: [u32; 2]) -> Result<()> {
        let [dimensions, name_length, kind] = self.u32s()?;
        ensure!(
            (1..=3).contains(&dimensions) && name_length <= 256,
            "wrong tensor"
        );
        let mut shape = Vec::new();
        for _ in 0..dimensions {
            let length = self.u32()?;
            ensure!((1..=51_866).contains(&length), "wrong tensor");
            shape.push(length);
        }
        let mut name = vec![0; name_length as usize];
        self.0.read_exact(&mut name)?;
        ensure!(
            name != b"decoder.token_embedding.weight" || shape == embedding,
            "wrong tensor"
        );
        let kind = ENCODINGS
            .iter()
            .find(|known| known.tensor == kind && (known.block == 1 || known.file == encoding))
            .context("wrong tensor")?;
        let values: u64 = shape.iter().map(|&length| u64::from(length)).product();
        ensure!(
            u64::from(shape[0]).is_multiple_of(kind.block),
            "wrong tensor"
        );
        self.0
            .seek_relative((values / kind.block * kind.block_bytes).try_into()?)?;
        Ok(())
    }

    fn u32(&mut self) -> Result<u32> {
        let [value] = self.u32s()?;
        Ok(value)
    }

    fn u32s<const N: usize>(&mut self) -> Result<[u32; N]> {
        let mut values = [0; N];
        for value in &mut values {
            let mut bytes = [0; 4];
            self.0.read_exact(&mut bytes)?;
            *value = u32::from_le_bytes(bytes);
        }
        Ok(values)
    }
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use super::*;

    const HEADER: usize = 12 * 4;
    const WORDS: usize = HEADER + 8 + 80 * 201 * 4;

    /// The smallest file that passes, with weights of zero.
    fn model() -> Vec<u8> {
        let mut file = Vec::new();
        let put = |file: &mut Vec<u8>, values: &[u32]| {
            file.extend(values.iter().flat_map(|value| value.to_le_bytes()));
        };
        put(&mut file, &[MAGIC, 51_864, 1500, 64, 1, 4, 448, 64, 1, 1]);
        put(&mut file, &[80, 2008, 80, 201]);
        put(&mut file, &[0; 80 * 201]);
        put(&mut file, &[1, 5]);
        file.extend(b"hello");
        let mut tensor = |name: &[u8], kind: u32, shape: [u32; 2], bytes: usize| {
            put(&mut file, &[2, name.len() as u32, kind]);
            put(&mut file, &shape);
            file.extend(name);
            file.resize(file.len() + bytes, 0);
        };
        let embedding = b"decoder.token_embedding.weight";
        tensor(embedding, 6, [64, 51_864], 51_864 * 2 * 22);
        for _ in 1..11 + 15 * 4 + 24 {
            tensor(b"other", 0, [2, 3], 24);
        }
        file
    }

    #[test]
    fn accepts_a_complete_model_only() {
        let good = model();
        check(Cursor::new(&good)).unwrap();

        for length in [0, 3, 4, HEADER, WORDS + 6, good.len() / 2, good.len() - 1] {
            assert!(check(Cursor::new(&good[..length])).is_err(), "{length}");
        }
        let mut long = good.clone();
        long.push(0);
        assert!(check(Cursor::new(&long)).is_err(), "too long");

        let first_tensor = WORDS + 4 + 4 + 5;
        for (what, at) in [
            ("magic", 0),
            ("vocabulary", 4),
            ("encoder state", 12),
            ("encoder heads", 16),
            ("encoder layers", 20),
            ("decoder heads", 32),
            ("decoder layers", 36),
            ("encoding", 44),
            ("mel filter", HEADER + 8),
            ("word count", WORDS),
            ("word length", WORDS + 4),
            ("dimensions", first_tensor),
            ("name length", first_tensor + 4),
            ("tensor encoding", first_tensor + 8),
            ("shape", first_tensor + 12),
        ] {
            // The last one is negative and ends in 008, like a valid encoding.
            for value in [0x4040_4040u32, u32::MAX, 4_000_000_008] {
                let mut bad = good.clone();
                bad[at..at + 4].copy_from_slice(&value.to_le_bytes());
                assert!(check(Cursor::new(&bad)).is_err(), "{what} = {value}");
            }
        }
    }
}
