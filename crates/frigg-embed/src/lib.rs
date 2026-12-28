//! Embeds text with all-MiniLM-L6-v2 on the CPU.
//!
//! This crate implements that one model. It reads the weights from the published `model.onnx`, and
//! computes the same vectors as an ONNX runtime except for rounding. The vector of a text does not
//! depend on the other texts of its batch or on the number of threads.

mod encoder;
mod kernels;
mod onnx;
mod team;

use std::io;
use std::path::Path;
use std::sync::Arc;

use encoder::Encoder;
use kernels::Kernels;
use onnx::WeightFile;

/// The loaded model.
pub struct Model {
    encoder: Arc<Encoder>,
}

impl Model {
    /// Loads the weights from `model.onnx`.
    pub fn load(model_file: &Path) -> io::Result<Self> {
        let weights = WeightFile::open(model_file)?;
        let read = |name: &str, shape: &[usize]| weights.read(name, shape);
        let encoder = Arc::new(Encoder::load(Kernels::detect(), &read)?);
        Ok(Self { encoder })
    }

    /// One vector of length 1 for each text, given as ids of the model's vocabulary.
    pub fn embed(&self, texts: &[Vec<u32>]) -> Vec<Vec<f32>> {
        self.encoder.encode(texts)
    }
}
