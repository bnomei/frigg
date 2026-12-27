//! Runs the local embedding model in ONNX Runtime.
//!
//! One call is one batch. The model reads every text of a batch padded to the longest one, and the
//! padding changes the last bits of a vector, so callers decide what belongs together.

use std::path::Path;

use ort::environment::Environment;
use ort::session::Session;
use ort::session::builder::GraphOptimizationLevel;
use ort::value::TensorRef;

use super::local_tokenizer::{LocalTokenizer, PADDING};

/// The model file and its tokenizer, ready to embed texts.
pub(super) struct LocalSession {
    tokenizer: LocalTokenizer,
    session: Session,
}

impl LocalSession {
    /// Loads `model_file` and the tokenizer files beside it.
    pub(super) fn load(environment: &Environment, model_file: &Path) -> Result<Self, String> {
        let read = |name| {
            let path = model_file.with_file_name(name);
            std::fs::read_to_string(&path)
                .map_err(|error| format!("failed to read {}: {error}", path.display()))
        };
        let tokenizer =
            LocalTokenizer::from_json(&read("tokenizer.json")?, &read("tokenizer_config.json")?)?;
        let threads = std::thread::available_parallelism().map_or(0, usize::from);
        let session = Session::builder(environment)
            .and_then(|builder| {
                builder
                    .with_optimization_level(GraphOptimizationLevel::Level3)?
                    .with_intra_threads(threads)?
                    .commit_from_file(model_file)
            })
            .map_err(onnx_error)?;
        Ok(Self { tokenizer, session })
    }

    /// One vector of length 1 for each text.
    pub(super) fn embed(&mut self, texts: &[String]) -> Result<Vec<Vec<f32>>, String> {
        let rows = texts
            .iter()
            .map(|text| self.tokenizer.encode(text))
            .collect::<Vec<_>>();
        let Some(width) = rows.iter().map(Vec::len).max() else {
            return Ok(Vec::new());
        };
        let mut ids = vec![i64::from(PADDING); rows.len() * width];
        let mut mask = vec![0_i64; ids.len()];
        for (row, (ids, mask)) in rows
            .iter()
            .zip(ids.chunks_mut(width).zip(mask.chunks_mut(width)))
        {
            mask[..row.len()].fill(1);
            for (to, from) in ids.iter_mut().zip(row) {
                *to = i64::from(*from);
            }
        }
        let types = vec![0_i64; ids.len()];
        self.run([rows.len(), width], &ids, &mask, &types)
            .map(|hidden| {
                let dimensions = hidden.len() / ids.len();
                hidden
                    .chunks(width * dimensions)
                    .zip(&rows)
                    .map(|(hidden, row)| {
                        sentence_vector(&hidden[..row.len() * dimensions], dimensions)
                    })
                    .collect()
            })
            .map_err(onnx_error)
    }

    /// The last hidden state: one vector for each id of each text.
    fn run(
        &mut self,
        shape: [usize; 2],
        ids: &[i64],
        mask: &[i64],
        types: &[i64],
    ) -> ort::Result<Vec<f32>> {
        let outputs = self.session.run(ort::inputs![
            "input_ids" => TensorRef::from_array_view((shape, ids))?,
            "attention_mask" => TensorRef::from_array_view((shape, mask))?,
            "token_type_ids" => TensorRef::from_array_view((shape, types))?,
        ])?;
        let (_, hidden) = outputs["last_hidden_state"].try_extract_tensor::<f32>()?;
        Ok(hidden.to_vec())
    }
}

fn onnx_error<E: std::fmt::Display>(error: E) -> String {
    format!("ONNX runtime error: {error}")
}

/// The mean of the vectors of all ids, scaled to length 1.
fn sentence_vector(hidden: &[f32], dimensions: usize) -> Vec<f32> {
    let mut vector = vec![0.0_f32; dimensions];
    for id in hidden.chunks(dimensions) {
        for (sum, value) in vector.iter_mut().zip(id) {
            *sum += value;
        }
    }
    let count = (hidden.len() / dimensions) as f32;
    for value in &mut vector {
        *value /= count;
    }
    let length = vector.iter().map(|value| value * value).sum::<f32>().sqrt();
    for value in &mut vector {
        *value /= length;
    }
    vector
}
