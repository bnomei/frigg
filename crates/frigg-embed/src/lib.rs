//! CPU inference for all-MiniLM-L6-v2 only. Results are independent of batch composition
//! and thread count, but may differ from an ONNX runtime in rounding.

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

/// MiniLM weights packed for the host CPU.
pub struct Model {
    encoder: Arc<Encoder>,
}

impl Model {
    /// Loads the expected MiniLM `model.onnx` export, not an arbitrary ONNX graph.
    /// Requires named, inline `f32` tensors of the expected shapes. The file must
    /// stay unchanged during loading; inference uses only the packed weights.
    pub fn load(model_file: &Path) -> io::Result<Self> {
        let weights = WeightFile::open(model_file)?;
        let read = |name: &str, shape: &[usize]| weights.read(name, shape);
        let encoder = Arc::new(Encoder::load(Kernels::detect(), &read)?);
        Ok(Self { encoder })
    }

    /// Mean-pools each text into a normalized 384-dimensional vector in input order.
    /// Supply 1–512 token IDs per text, including special tokens but no padding:
    /// every supplied position participates in attention and pooling.
    ///
    /// # Panics
    /// Empty texts, sequences longer than 512 tokens or IDs outside `0..30522` can panic.
    pub fn embed(&self, texts: &[Vec<u32>]) -> Vec<Vec<f32>> {
        self.encoder.encode(texts)
    }
}
