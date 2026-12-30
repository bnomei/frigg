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
    /// Loads the weights from `model.onnx`.
    pub fn load(model_file: &Path) -> io::Result<Self> {
        let weights = WeightFile::open(model_file)?;
        let read = |name: &str, shape: &[usize]| weights.read(name, shape);
        let encoder = Arc::new(Encoder::load(Kernels::detect(), &read)?);
        Ok(Self { encoder })
    }

    /// Returns one unit vector per text, in input order. Each text must contain
    /// 1 to 512 valid vocabulary IDs.
    pub fn embed(&self, texts: &[Vec<u32>]) -> Vec<Vec<f32>> {
        self.encoder.encode(texts)
    }
}
