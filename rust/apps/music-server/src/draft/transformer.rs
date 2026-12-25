use std::rc::Rc;

use super::weights::{Matrix, Weights};

const EPSILON: f32 = 1e-5;
const LONGEST: usize = 1024;
const RECTIFIED: u8 = 0;
const SWISH: u8 = 2;

type Vector = Vec<f32>;

struct Linear {
    weight: Matrix,
    bias: Option<Vector>,
}

struct Norm {
    gamma: Vector,
    beta: Vector,
}

struct Block {
    norm: Norm,
    linears: Vec<Linear>,
}

struct EncoderLayer {
    own: Block,
    forward: Block,
}

struct DecoderLayer {
    own: Block,
    source: Block,
    forward: Block,
}

pub struct Transformer {
    encoder: Vec<EncoderLayer>,
    decoder: Vec<DecoderLayer>,
    encoder_norm: Option<Norm>,
    decoder_norm: Option<Norm>,
    source_words: Matrix,
    target_words: Matrix,
    places: Vector,
    projection: Linear,
    heads: usize,
    word_scale: f32,
    activation: u8,
    norms_come_first: bool,
    starts_from_nothing: bool,
}

#[derive(Clone, Default)]
struct Kept {
    keys: Vec<Rc<[f32]>>,
    values: Vec<Rc<[f32]>>,
}

#[derive(Clone)]
pub struct State(Vec<Kept>);

pub struct Source(Vec<Kept>);

impl Linear {
    fn read(weights: &Weights, name: &str) -> Result<Linear, String> {
        let bias = format!("{name}/bias");
        Ok(Linear {
            weight: weights.matrix(&format!("{name}/weight"))?,
            bias: weights.has(&bias).then(|| weights.floats(&bias)).transpose()?,
        })
    }

    fn of(&self, input: &[f32]) -> Vector {
        let mut output = self.weight.times(input);
        if let Some(bias) = &self.bias {
            add(&mut output, bias);
        }
        output
    }
}

impl Norm {
    fn read(weights: &Weights, name: &str) -> Result<Norm, String> {
        Ok(Norm {
            gamma: weights.floats(&format!("{name}/layer_norm/gamma"))?,
            beta: weights.floats(&format!("{name}/layer_norm/beta"))?,
        })
    }

    fn of(&self, input: &[f32]) -> Vector {
        let count = input.len() as f32;
        let mean = input.iter().sum::<f32>() / count;
        let variance = input.iter().map(|value| (value - mean).powi(2)).sum::<f32>() / count;
        let scale = 1.0 / (variance + EPSILON).sqrt();
        let learned = self.gamma.iter().zip(&self.beta);
        input
            .iter()
            .zip(learned)
            .map(|(value, (gamma, beta))| (value - mean) * scale * gamma + beta)
            .collect()
    }
}

impl Block {
    fn read(weights: &Weights, name: &str, linears: usize) -> Result<Block, String> {
        Ok(Block {
            norm: Norm::read(weights, name)?,
            linears: (0..linears)
                .map(|at| Linear::read(weights, &format!("{name}/linear_{at}")))
                .collect::<Result<_, _>>()?,
        })
    }
}

fn add(output: &mut [f32], other: &[f32]) {
    output.iter_mut().zip(other).for_each(|(value, other)| *value += other);
}

fn attended(query: &[f32], kept: &Kept, heads: usize) -> Vector {
    let size = query.len() / heads;
    let scale = 1.0 / (size as f32).sqrt();
    let mut output = vec![0.0; query.len()];
    for (head, (output, query)) in output.chunks_mut(size).zip(query.chunks(size)).enumerate() {
        let part = head * size..(head + 1) * size;
        let mut shares: Vector = kept
            .keys
            .iter()
            .map(|key| scale * query.iter().zip(&key[part.clone()]).map(|(a, b)| a * b).sum::<f32>())
            .collect();
        let largest = shares.iter().copied().fold(f32::MIN, f32::max);
        shares.iter_mut().for_each(|share| *share = (*share - largest).exp());
        let whole: f32 = shares.iter().sum();
        for (share, value) in shares.iter().zip(&kept.values) {
            let value = &value[part.clone()];
            output
                .iter_mut()
                .zip(value)
                .for_each(|(output, value)| *output += share / whole * value);
        }
    }
    output
}

/// The places' marks for a model that leaves them out: OpenNMT-tf's, which count from one and keep the
/// sines apart from the cosines.
fn waves(width: usize) -> Vector {
    let half = width / 2;
    let step = 10_000_f32.ln() / (half - 1) as f32;
    let angle = |place: usize, at: usize| place as f32 * (-(at as f32) * step).exp();
    (1..=LONGEST)
        .flat_map(|place| {
            let sines = (0..half).map(move |at| angle(place, at).sin());
            sines.chain((0..half).map(move |at| angle(place, at).cos()))
        })
        .collect()
}

impl Transformer {
    pub fn new(weights: Weights) -> Result<Transformer, String> {
        let layers = |side: &str| {
            (0..)
                .map(|at| format!("{side}/layer_{at}"))
                .take_while(|name| weights.has(&format!("{name}/self_attention/linear_0/weight")))
                .collect::<Vec<String>>()
        };
        let block =
            |layer: &str, name: &str, linears: usize| Block::read(&weights, &format!("{layer}/{name}"), linears);
        let encoder = layers("encoder")
            .iter()
            .map(|layer| {
                Ok(EncoderLayer {
                    own: block(layer, "self_attention", 2)?,
                    forward: block(layer, "ffn", 2)?,
                })
            })
            .collect::<Result<Vec<_>, String>>()?;
        let decoder = layers("decoder")
            .iter()
            .map(|layer| {
                Ok(DecoderLayer {
                    own: block(layer, "self_attention", 2)?,
                    source: block(layer, "attention", 3)?,
                    forward: block(layer, "ffn", 2)?,
                })
            })
            .collect::<Result<Vec<_>, String>>()?;
        let last_norm = |side: &str| {
            let has = weights.has(&format!("{side}/layer_norm/gamma"));
            has.then(|| Norm::read(&weights, side)).transpose()
        };
        let is_set = |names: [&str; 2]| names.iter().find_map(|name| weights.setting(name)).map(|set| set != 0);
        let source_words = weights
            .matrix("encoder/embeddings_0/weight")
            .or_else(|_| weights.matrix("encoder/embeddings/weight"))?;
        let activation = weights.setting("decoder/activation").unwrap_or(RECTIFIED);
        let is_other_kind = is_set(["with_relative_position", "decoder/alibi"]) == Some(true)
            || ![RECTIFIED, SWISH].contains(&activation);
        if encoder.is_empty() || decoder.is_empty() || is_other_kind {
            return Err("the model is of a kind this cannot run".into());
        }
        let is_scaled = is_set(["decoder/scale_embeddings", "decoder/embeddings/multiply_by_sqrt_depth"]);
        Ok(Transformer {
            encoder_norm: last_norm("encoder")?,
            decoder_norm: last_norm("decoder")?,
            target_words: weights.matrix("decoder/embeddings/weight")?,
            places: weights
                .floats("decoder/position_encodings/encodings")
                .unwrap_or_else(|_| waves(source_words.width())),
            projection: Linear::read(&weights, "decoder/projection")?,
            heads: weights
                .setting("decoder/num_heads")
                .or_else(|| weights.setting("num_heads"))
                .map_or(8, usize::from),
            word_scale: if is_scaled == Some(false) {
                1.0
            } else {
                (source_words.width() as f32).sqrt()
            },
            norms_come_first: weights.setting("decoder/pre_norm") != Some(0),
            starts_from_nothing: weights.setting("decoder/start_from_zero_embedding") == Some(1),
            activation,
            source_words,
            encoder,
            decoder,
        })
    }

    fn placed(&self, words: &Matrix, word: Option<usize>, at: usize) -> Vector {
        let width = words.width();
        let mut input = match word {
            Some(word) => words.row(word).map(|value| value * self.word_scale).collect(),
            None => vec![0.0; width],
        };
        add(&mut input, self.places.get(at * width..(at + 1) * width).unwrap_or(&[]));
        input
    }

    fn with(&self, input: Vector, norm: &Norm, inner: impl FnOnce(&[f32]) -> Vector) -> Vector {
        if self.norms_come_first {
            let mut output = inner(&norm.of(&input));
            add(&mut output, &input);
            return output;
        }
        let mut output = inner(&input);
        add(&mut output, &input);
        norm.of(&output)
    }

    fn forward(&self, block: &Block, input: Vector) -> Vector {
        self.with(input, &block.norm, |input| {
            let mut wide = block.linears[0].of(input);
            for value in &mut wide {
                *value = if self.activation == SWISH {
                    *value / (1.0 + (-*value).exp())
                } else {
                    value.max(0.0)
                };
            }
            block.linears[1].of(&wide)
        })
    }

    pub fn source(&self, words: &[usize]) -> Source {
        let mut line: Vec<Vector> = words
            .iter()
            .enumerate()
            .take_while(|(at, _)| at * self.source_words.width() < self.places.len())
            .map(|(at, word)| self.placed(&self.source_words, Some(*word), at))
            .collect();
        for layer in &self.encoder {
            line = self.encoded(layer, line);
        }
        if let Some(norm) = &self.encoder_norm {
            line = line.iter().map(|input| norm.of(input)).collect();
        }
        let seen = |layer: &DecoderLayer| {
            let pairs = line.iter().map(|input| layer.source.linears[1].of(input));
            let mut kept = Kept::default();
            pairs.for_each(|pair| kept.add(&pair));
            kept
        };
        Source(self.decoder.iter().map(seen).collect())
    }

    fn encoded(&self, layer: &EncoderLayer, line: Vec<Vector>) -> Vec<Vector> {
        let block = &layer.own;
        let mut kept = Kept::default();
        let queries: Vec<Vector> = line
            .iter()
            .map(|input| {
                let normed = self.norms_come_first.then(|| block.norm.of(input));
                let mut parts = block.linears[0].of(normed.as_ref().unwrap_or(input));
                kept.add(&parts.split_off(input.len()));
                parts
            })
            .collect();
        line.into_iter()
            .zip(queries)
            .map(|(input, query)| {
                let output = self.with(input, &block.norm, |_| {
                    block.linears[1].of(&attended(&query, &kept, self.heads))
                });
                self.forward(&layer.forward, output)
            })
            .collect()
    }

    pub fn start(&self) -> State {
        State(vec![Kept::default(); self.decoder.len()])
    }

    pub fn next(&self, source: &Source, state: &mut State, word: usize, at: usize) -> Vector {
        let word = (at > 0 || !self.starts_from_nothing).then_some(word);
        let mut input = self.placed(&self.target_words, word, at);
        for ((layer, kept), source) in self.decoder.iter().zip(&mut state.0).zip(&source.0) {
            input = self.with(input, &layer.own.norm, |input| {
                let mut query = layer.own.linears[0].of(input);
                kept.add(&query.split_off(input.len()));
                layer.own.linears[1].of(&attended(&query, kept, self.heads))
            });
            input = self.with(input, &layer.source.norm, |input| {
                let query = layer.source.linears[0].of(input);
                layer.source.linears[2].of(&attended(&query, source, self.heads))
            });
            input = self.forward(&layer.forward, input);
        }
        if let Some(norm) = &self.decoder_norm {
            input = norm.of(&input);
        }
        self.projection.of(&input)
    }
}

impl Kept {
    fn add(&mut self, pair: &[f32]) {
        let (key, value) = pair.split_at(pair.len() / 2);
        self.keys.push(key.into());
        self.values.push(value.into());
    }
}
