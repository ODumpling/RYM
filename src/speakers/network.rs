//! NVIDIA Nemotron 3 Diarization, a transformer that hears who speaks when.
//!
//! The math follows its [reference](https://huggingface.co/nvidia/Nemotron-3-Diarization).

use std::path::Path;

use anyhow::Result;

use super::gguf::Gguf;
use super::math::{add, add_to_rows, gelu, multiply_rows, normalize, product, relu, softmax};
use super::mel;

/// It can tell so many speakers apart. They are in the order in which they first spoke.
pub const SPEAKERS: usize = 8;
/// The numbers that stand for a step of sound.
pub const WIDTH: usize = 512;
/// The frames in a step.
pub const STACK: usize = 8;

const LAYERS: usize = 31;
const HEADS: usize = 8;
const HEAD: usize = WIDTH / HEADS;
const HIDDEN: usize = 4 * WIDTH;
const NARROW: usize = 192;

/// How sure the network is that each speaker speaks, for one frame.
pub type Activity = [f32; SPEAKERS];

/// The weights of the layers stay as small as in the file, and only one layer at a time is unpacked.
pub struct Network {
    file: Gguf,
    embed: Vec<f32>,
    silence: Vec<f32>,
    norm: Norm,
    last_norm: Norm,
    layers: Vec<Layer>,
    narrow: Linear,
    upsample: Linear,
    head: Linear,
    speakers: Linear,
}

struct Norm {
    scale: Vec<f32>,
    shift: Vec<f32>,
}

struct Linear {
    weight: Vec<f32>,
    bias: Vec<f32>,
}

struct Layer {
    attention: String,
    mix: Packed,
    norm: Norm,
    second_norm: Norm,
    expand: Packed,
    contract: Packed,
}

/// The weight is the name of a tensor.
struct Packed {
    weight: String,
    bias: Vec<f32>,
}

impl Network {
    pub fn load(path: &Path) -> Result<Self> {
        let file = Gguf::open(path)?;
        let read = |name: &str, shape: &[usize]| {
            file.check(name, shape)?;
            Ok::<_, anyhow::Error>(file.read(name))
        };
        let norm = |name: &str| {
            Ok::<_, anyhow::Error>(Norm {
                scale: read(&format!("{name}.weight"), &[WIDTH])?,
                shift: read(&format!("{name}.bias"), &[WIDTH])?,
            })
        };
        let linear = |name: &str, from: usize, to: usize| {
            Ok::<_, anyhow::Error>(Linear {
                weight: read(&format!("{name}.weight"), &[from, to])?,
                bias: read(&format!("{name}.bias"), &[to])?,
            })
        };
        let packed = |name: &str, from: usize, to: usize| {
            let weight = format!("{name}.weight");
            file.check(&weight, &[from, to])?;
            let bias = read(&format!("{name}.bias"), &[to])?;
            Ok::<_, anyhow::Error>(Packed { weight, bias })
        };
        let layers = (0..LAYERS).map(|index| {
            let name = |part: &str| format!("encoder.layers.{index}.{part}");
            let attention = name("attn.w_qkv.weight");
            file.check(&attention, &[WIDTH, 3 * WIDTH])?;
            Ok(Layer {
                attention,
                mix: packed(&name("attn.out_proj"), WIDTH, WIDTH)?,
                norm: norm(&name("norm1"))?,
                second_norm: norm(&name("norm2"))?,
                expand: packed(&name("ffn.net.0"), WIDTH, HIDDEN)?,
                contract: packed(&name("ffn.net.3"), HIDDEN, WIDTH)?,
            })
        });
        let kernel = read("subpixel_upsample.weight", &[3, NARROW, NARROW * STACK])?;
        Ok(Self {
            embed: read(
                "encoder.pre_encode.proj.weight",
                &[STACK * mel::BANDS, WIDTH],
            )?,
            silence: read("learnable_sil_emb", &[WIDTH])?,
            norm: norm("encoder.embed_norm")?,
            last_norm: norm("encoder.final_norm")?,
            layers: layers.collect::<Result<_>>()?,
            narrow: linear("encoder_proj", WIDTH, NARROW)?,
            upsample: Linear {
                weight: by_time(&kernel),
                bias: read("subpixel_upsample.bias", &[NARROW * STACK])?,
            },
            head: linear("head.first_hidden_to_hidden", NARROW, NARROW)?,
            speakers: linear("head.single_hidden_to_spks", NARROW, SPEAKERS)?,
            file,
        })
    }

    pub fn mel(&self) -> Result<mel::Mel> {
        const NAME: &str = "preprocessor.fb";
        self.file.check(NAME, &[mel::BINS, mel::BANDS])?;
        Ok(mel::Mel::new(self.file.read(NAME)))
    }

    /// Stands for a step in which nobody speaks.
    pub fn silence(&self) -> &[f32] {
        &self.silence
    }

    /// Turns every [`STACK`] frames into a step. The last ones may be fewer.
    pub fn embed(&self, frames: &[f32]) -> Vec<f32> {
        let mut frames = frames.to_vec();
        frames.resize(frames.len().next_multiple_of(STACK * mel::BANDS), 0.0);
        let mut steps = vec![0.0; frames.len() / (STACK * mel::BANDS) * WIDTH];
        multiply_rows(&frames, &self.embed, STACK * mel::BANDS, &mut steps);
        steps
    }

    /// The activity in each frame of the steps, which it all hears at once.
    pub fn listen(&self, steps: &[f32]) -> Vec<Activity> {
        let count = steps.len() / WIDTH;
        let mut x = steps.to_vec();
        self.norm.apply(&mut x);
        let mut pass = Pass::new(count);
        for layer in &self.layers {
            pass.attend(&self.file, layer, &mut x);
            pass.think(&self.file, layer, &mut x);
        }
        self.last_norm.apply(&mut x);

        // Each step also hears the narrow form of its two neighbours, for its frames.
        let narrow = self.narrow.apply(&x);
        let mut near = vec![0.0; count * 3 * NARROW];
        for (index, near) in near
            .as_chunks_mut::<{ 3 * NARROW }>()
            .0
            .iter_mut()
            .enumerate()
        {
            for (place, near) in near.as_chunks_mut::<NARROW>().0.iter_mut().enumerate() {
                if let Some(step) = (index + place).checked_sub(1).filter(|step| *step < count) {
                    near.copy_from_slice(&narrow[step * NARROW..][..NARROW]);
                }
            }
        }
        let mut frames = self.upsample.apply(&near);
        relu(&mut frames);
        let mut hidden = self.head.apply(&frames);
        relu(&mut hidden);
        let scores = self.speakers.apply(&hidden);
        let (scores, _) = scores.as_chunks::<SPEAKERS>();
        let probability = |score: f32| 1.0 / (1.0 + (-score).exp());
        scores
            .iter()
            .map(|scores| scores.map(probability))
            .collect()
    }
}

/// Turns the kernel from times in channels to channels in times, so that it is a plain matrix.
fn by_time(kernel: &[f32]) -> Vec<f32> {
    let mut matrix = Vec::with_capacity(kernel.len());
    for filter in kernel.as_chunks::<{ 3 * NARROW }>().0.iter() {
        for time in 0..3 {
            matrix.extend(filter.iter().skip(time).step_by(3));
        }
    }
    matrix
}

impl Norm {
    fn apply(&self, rows: &mut [f32]) {
        normalize(rows, &self.scale, &self.shift);
    }
}

impl Linear {
    fn apply(&self, rows: &[f32]) -> Vec<f32> {
        let width = self.weight.len() / self.bias.len();
        let mut out = vec![0.0; rows.len() / width * self.bias.len()];
        multiply_rows(rows, &self.weight, width, &mut out);
        add_to_rows(&mut out, &self.bias);
        out
    }
}

/// The memory that every layer uses again.
struct Pass {
    weight: Vec<f32>,
    normed: Vec<f32>,
    queries_keys_values: Vec<f32>,
    heads: [Vec<f32>; 3],
    shares: Vec<f32>,
    heard: Vec<f32>,
    joined: Vec<f32>,
    hidden: Vec<f32>,
    spare: Vec<f32>,
    /// For each step, how far to turn each pair of numbers, so that attention knows the distances.
    turns: Vec<(f32, f32)>,
}

impl Pass {
    fn new(steps: usize) -> Self {
        let speeds = (0..HEAD / 2).map(|pair| 10_000f32.powf(-2.0 * pair as f32 / HEAD as f32));
        let speeds: Vec<f32> = speeds.collect();
        let turns = (0..steps).flat_map(|step| {
            let angles = speeds.iter().map(move |speed| step as f32 * speed);
            angles.map(|angle| (angle.cos(), angle.sin()))
        });
        Self {
            weight: Vec::new(),
            normed: Vec::new(),
            queries_keys_values: vec![0.0; steps * 3 * WIDTH],
            heads: [(); 3].map(|()| vec![0.0; steps * HEAD]),
            shares: vec![0.0; steps * steps],
            heard: vec![0.0; steps * HEAD],
            joined: vec![0.0; steps * WIDTH],
            hidden: vec![0.0; steps * HIDDEN],
            spare: Vec::new(),
            turns: turns.collect(),
        }
    }

    fn attend(&mut self, file: &Gguf, layer: &Layer, x: &mut [f32]) {
        let steps = x.len() / WIDTH;
        self.normed.clear();
        self.normed.extend_from_slice(x);
        layer.norm.apply(&mut self.normed);
        file.read_into(&layer.attention, &mut self.weight);
        multiply_rows(
            &self.normed,
            &self.weight,
            WIDTH,
            &mut self.queries_keys_values,
        );
        for head in 0..HEADS {
            for (part, rows) in self.heads.iter_mut().enumerate() {
                let start = part * WIDTH + head * HEAD;
                let all = self
                    .queries_keys_values
                    .as_chunks::<{ 3 * WIDTH }>()
                    .0
                    .iter();
                for (to, from) in rows.as_chunks_mut::<HEAD>().0.iter_mut().zip(all) {
                    to.copy_from_slice(&from[start..start + HEAD]);
                }
            }
            let [queries, keys, values] = &mut self.heads;
            for rows in [&mut *queries, &mut *keys] {
                let turns = self.turns.as_chunks::<{ HEAD / 2 }>().0.iter();
                for (row, turns) in rows.as_chunks_mut::<HEAD>().0.iter_mut().zip(turns) {
                    let (first, second) = row.split_at_mut(HEAD / 2);
                    for ((a, b), (cos, sin)) in first.iter_mut().zip(second).zip(turns) {
                        (*a, *b) = (*a * cos - *b * sin, *b * cos + *a * sin);
                    }
                }
            }
            let scale = 1.0 / (HEAD as f32).sqrt();
            queries.iter_mut().for_each(|value| *value *= scale);
            multiply_rows(queries, keys, HEAD, &mut self.shares);
            self.shares.chunks_exact_mut(steps).for_each(softmax);
            product(&self.shares, values, steps, &mut self.heard);
            let joined = self.joined.as_chunks_mut::<WIDTH>().0.iter_mut();
            for (to, from) in joined.zip(self.heard.as_chunks::<HEAD>().0.iter()) {
                to[head * HEAD..][..HEAD].copy_from_slice(from);
            }
        }
        file.read_into(&layer.mix.weight, &mut self.weight);
        multiply_rows(&self.joined, &self.weight, WIDTH, &mut self.normed);
        add_to_rows(&mut self.normed, &layer.mix.bias);
        add(x, &self.normed);
    }

    fn think(&mut self, file: &Gguf, layer: &Layer, x: &mut [f32]) {
        self.normed.clear();
        self.normed.extend_from_slice(x);
        layer.second_norm.apply(&mut self.normed);
        file.read_into(&layer.expand.weight, &mut self.weight);
        multiply_rows(&self.normed, &self.weight, WIDTH, &mut self.hidden);
        add_to_rows(&mut self.hidden, &layer.expand.bias);
        gelu(&mut self.hidden, &mut self.spare);
        file.read_into(&layer.contract.weight, &mut self.weight);
        multiply_rows(&self.hidden, &self.weight, HIDDEN, &mut self.normed);
        add_to_rows(&mut self.normed, &layer.contract.bias);
        add(x, &self.normed);
    }
}
