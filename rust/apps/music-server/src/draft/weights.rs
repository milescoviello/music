use std::collections::HashMap;
use std::fs::File;
use std::io::{BufReader, Read};
use std::path::Path;
use std::sync::Arc;

use multiversion::multiversion;

const OLDEST: u32 = 4;
const NEWEST: u32 = 6;
const FLOATS: u8 = 0;
const BYTES: u8 = 1;
const MOST_BYTES: u32 = 1 << 30;

struct Tensor {
    dimensions: Vec<usize>,
    kind: u8,
    bytes: Vec<u8>,
}

pub struct Weights(HashMap<String, Arc<Tensor>>);

#[derive(Clone)]
pub struct Matrix {
    tensor: Arc<Tensor>,
    scales: Vec<f32>,
}

struct Reader<R>(R);

impl<R: Read> Reader<R> {
    fn bytes<const N: usize>(&mut self) -> std::io::Result<[u8; N]> {
        let mut bytes = [0; N];
        self.0.read_exact(&mut bytes)?;
        Ok(bytes)
    }

    fn number(&mut self) -> std::io::Result<u32> {
        self.bytes().map(u32::from_le_bytes)
    }

    fn many(&mut self, count: u32) -> std::io::Result<Vec<u8>> {
        if count > MOST_BYTES {
            return Err(std::io::Error::other("a tensor too big to be right"));
        }
        let mut bytes = vec![0; count as usize];
        self.0.read_exact(&mut bytes)?;
        Ok(bytes)
    }

    fn name(&mut self) -> std::io::Result<String> {
        let size = self.bytes().map(u16::from_le_bytes)?;
        let name = self.many(size.into())?;
        Ok(String::from_utf8_lossy(&name).trim_end_matches('\0').to_string())
    }

    fn tensor(&mut self) -> std::io::Result<Tensor> {
        let [rank] = self.bytes()?;
        let dimensions = (0..rank)
            .map(|_| self.number().map(|size| size as usize))
            .collect::<std::io::Result<_>>()?;
        let [kind] = self.bytes()?;
        let size = self.number()?;
        Ok(Tensor {
            dimensions,
            kind,
            bytes: self.many(size)?,
        })
    }

    fn weights(&mut self) -> std::io::Result<Weights> {
        let version = self.number()?;
        if !(OLDEST..=NEWEST).contains(&version) {
            return Err(std::io::Error::other(format!("a model of version {version}")));
        }
        self.name()?;
        self.number()?;
        let mut tensors = HashMap::new();
        for _ in 0..self.number()? {
            let name = self.name()?;
            tensors.insert(name, Arc::new(self.tensor()?));
        }
        for _ in 0..self.number()? {
            let (alias, name) = (self.name()?, self.name()?);
            for part in ["", "_scale"] {
                if let Some(tensor) = tensors.get(&format!("{name}{part}")).cloned() {
                    tensors.insert(format!("{alias}{part}"), tensor);
                }
            }
        }
        Ok(Weights(tensors))
    }
}

impl Weights {
    pub fn read(path: &Path) -> Result<Weights, String> {
        let failed = |error: std::io::Error| format!("{}: {error}", path.display());
        let file = File::open(path).map_err(failed)?;
        Reader(BufReader::new(file)).weights().map_err(failed)
    }

    pub fn has(&self, name: &str) -> bool {
        self.0.contains_key(name)
    }

    pub fn setting(&self, name: &str) -> Option<u8> {
        self.0.get(name)?.bytes.first().copied()
    }

    pub fn floats(&self, name: &str) -> Result<Vec<f32>, String> {
        let tensor = self.0.get(name).filter(|tensor| tensor.kind == FLOATS);
        let tensor = tensor.ok_or_else(|| format!("the model has no {name}"))?;
        let (numbers, _) = tensor.bytes.as_chunks::<4>();
        Ok(numbers.iter().map(|number| f32::from_le_bytes(*number)).collect())
    }

    pub fn matrix(&self, name: &str) -> Result<Matrix, String> {
        let tensor = self
            .0
            .get(name)
            .filter(|tensor| tensor.kind == BYTES && tensor.dimensions.len() == 2);
        let tensor = tensor.cloned().ok_or_else(|| format!("the model has no {name}"))?;
        let scales = self.floats(&format!("{name}_scale"))?;
        if tensor.dimensions[0] != scales.len() || tensor.dimensions[0] * tensor.dimensions[1] != tensor.bytes.len() {
            return Err(format!("the model's {name} is not whole"));
        }
        Ok(Matrix { tensor, scales })
    }
}

#[multiversion(targets("x86_64+avx2"))]
fn products(rows: &[u8], input: &[i8]) -> Vec<i32> {
    rows.chunks_exact(input.len())
        .map(|row| {
            let pairs = row.iter().zip(input);
            pairs
                .map(|(weight, value)| i32::from(*weight as i8) * i32::from(*value))
                .sum()
        })
        .collect()
}

impl Matrix {
    pub fn width(&self) -> usize {
        self.tensor.dimensions[1]
    }

    pub fn row(&self, at: usize) -> impl Iterator<Item = f32> {
        let width = self.width();
        let scale = self.scales[at];
        let row = &self.tensor.bytes[at * width..(at + 1) * width];
        row.iter().map(move |weight| f32::from(*weight as i8) / scale)
    }

    pub fn times(&self, input: &[f32]) -> Vec<f32> {
        let largest = input.iter().fold(0.0_f32, |largest, value| largest.max(value.abs()));
        let scale = if largest > 0.0 { 127.0 / largest } else { 1.0 };
        let input: Vec<i8> = input
            .iter()
            .map(|value| (value * scale).round_ties_even() as i8)
            .collect();
        products(&self.tensor.bytes, &input)
            .into_iter()
            .zip(&self.scales)
            .map(|(product, row_scale)| product as f32 / (scale * row_scale))
            .collect()
    }
}
