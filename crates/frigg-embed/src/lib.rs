//! Offline CPU inference for all-MiniLM-L6-v2. Use [`TextModel`] for text or
//! [`Model`] for unpadded WordPiece IDs. Results are independent of batch composition
//! and thread count, but may differ from an ONNX runtime in rounding.

mod encoder;
mod kernels;
mod onnx;
mod team;
mod tokenizer;

use std::io;
use std::path::Path;
use std::sync::Arc;

use encoder::Encoder;
use kernels::Kernels;
use onnx::WeightFile;
use tokenizer::LocalTokenizer;

/// MiniLM with the WordPiece vocabulary and sequence limit from the same snapshot.
pub struct TextModel {
    tokenizer: LocalTokenizer,
    model: Model,
}

impl TextModel {
    /// Loads `model.onnx`, `tokenizer.json` and `tokenizer_config.json` from one directory.
    /// The caller must supply a verified snapshot. Loading does not check vocabulary
    /// IDs against the model's embedding table.
    pub fn load(model_file: &Path) -> Result<Self, String> {
        let failed = |path: &Path, error| format!("failed to read {}: {error}", path.display());
        let read = |name| {
            let path = model_file.with_file_name(name);
            std::fs::read_to_string(&path).map_err(|error| failed(&path, error))
        };
        Ok(Self {
            tokenizer: LocalTokenizer::from_json(
                &read("tokenizer.json")?,
                &read("tokenizer_config.json")?,
            )?,
            model: Model::load(model_file).map_err(|error| failed(model_file, error))?,
        })
    }

    /// Returns one normalized 384-dimensional vector per input, in order.
    /// The token limit includes both `[CLS]` and `[SEP]` and never exceeds 512.
    ///
    /// # Panics
    /// A mismatched vocabulary can produce out-of-range IDs for [`Model::embed`].
    pub fn embed_texts(&self, input: &[String]) -> Vec<Vec<f32>> {
        let texts = input
            .iter()
            .map(|text| self.tokenizer.encode(text))
            .collect::<Vec<_>>();
        self.model.embed(&texts)
    }
}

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
