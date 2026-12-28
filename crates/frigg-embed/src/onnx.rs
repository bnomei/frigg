//! Reads the weights out of `model.onnx`.
//!
//! An ONNX file is one protobuf message. Only the fields on the way to the weights are read, by the
//! numbers that the public `onnx.proto` gives them. The operators in the file are not needed,
//! because `encoder` implements the one model that this crate supports.

use std::collections::HashMap;
use std::fs::File;
use std::io::{self, BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

const MODEL_GRAPH: u64 = 7;
const GRAPH_WEIGHT: u64 = 5;
const WEIGHT_SHAPE: u64 = 1;
const WEIGHT_TYPE: u64 = 2;
const WEIGHT_NAME: u64 = 8;
const WEIGHT_BYTES: u64 = 9;
/// The `data_type` of little-endian 32-bit floats.
const FLOAT: u64 = 1;

/// Where each weight lies in the file.
pub(crate) struct WeightFile {
    path: PathBuf,
    weights: HashMap<String, Weight>,
}

#[derive(Default)]
struct Weight {
    shape: Vec<u64>,
    data_type: u64,
    offset: u64,
    bytes: u64,
}

impl WeightFile {
    pub(crate) fn open(path: &Path) -> io::Result<Self> {
        let mut reader = Reader::new(BufReader::new(File::open(path)?))?;
        let mut weights = HashMap::new();
        let end = reader.end;
        while let Some((field, value)) = reader.field(end)? {
            let (MODEL_GRAPH, Value::Bytes(graph_end)) = (field, value) else {
                reader.skip(value)?;
                continue;
            };
            while let Some((field, value)) = reader.field(graph_end)? {
                if let (GRAPH_WEIGHT, Value::Bytes(weight_end)) = (field, value) {
                    let (name, weight) = reader.weight(weight_end)?;
                    weights.insert(name, weight);
                } else {
                    reader.skip(value)?;
                }
            }
        }
        Ok(Self {
            path: path.to_owned(),
            weights,
        })
    }

    /// Reads one weight, which must have this shape.
    pub(crate) fn read(&self, name: &str, shape: &[usize]) -> io::Result<Vec<f32>> {
        let weight = self
            .weights
            .get(name)
            .ok_or_else(|| invalid(format!("the model has no weight {name}")))?;
        let length = shape.iter().product::<usize>();
        let same_shape = weight
            .shape
            .iter()
            .copied()
            .eq(shape.iter().map(|n| *n as u64));
        if !same_shape || weight.data_type != FLOAT || weight.bytes != length as u64 * 4 {
            return Err(invalid(format!(
                "the weight {name} has another shape or type"
            )));
        }
        // Each call opens the file, so that threads can read different weights at once.
        let mut file = File::open(&self.path)?;
        file.seek(SeekFrom::Start(weight.offset))?;
        let mut values = Vec::with_capacity(length);
        let mut buffer = [0; 1 << 14];
        while values.len() < length {
            let part = &mut buffer[..((length - values.len()) * 4).min(1 << 14)];
            file.read_exact(part)?;
            let (floats, _) = part.as_chunks::<4>();
            values.extend(floats.iter().map(|bytes| f32::from_le_bytes(*bytes)));
        }
        Ok(values)
    }
}

/// The value of a field. The content of `Bytes` follows in the file and ends at this offset.
#[derive(Clone, Copy)]
enum Value {
    Number(u64),
    Bytes(u64),
}

/// Reads protobuf fields from a file and keeps track of its position.
struct Reader {
    input: BufReader<File>,
    at: u64,
    end: u64,
}

impl Reader {
    fn new(mut input: BufReader<File>) -> io::Result<Self> {
        let end = input.seek(SeekFrom::End(0))?;
        input.rewind()?;
        Ok(Self { input, at: 0, end })
    }

    /// The next field before `end`. The reader then stands at the content of `Bytes`.
    fn field(&mut self, end: u64) -> io::Result<Option<(u64, Value)>> {
        if self.at >= end {
            return Ok(None);
        }
        let key = self.number()?;
        let value = match key & 7 {
            0 => Value::Number(self.number()?),
            1 => Value::Bytes(self.at + 8),
            2 => {
                let length = self.number()?;
                Value::Bytes(self.at.saturating_add(length))
            }
            5 => Value::Bytes(self.at + 4),
            _ => return Err(invalid("the model file is damaged".to_owned())),
        };
        if matches!(value, Value::Bytes(content_end) if content_end > end) {
            return Err(invalid("the model file ends early".to_owned()));
        }
        Ok(Some((key >> 3, value)))
    }

    fn weight(&mut self, end: u64) -> io::Result<(String, Weight)> {
        let (mut name, mut weight) = (String::new(), Weight::default());
        while let Some((field, value)) = self.field(end)? {
            match (field, value) {
                (WEIGHT_SHAPE, Value::Number(length)) => weight.shape.push(length),
                (WEIGHT_SHAPE, Value::Bytes(shape_end)) => {
                    while self.at < shape_end {
                        let length = self.number()?;
                        weight.shape.push(length);
                    }
                }
                (WEIGHT_TYPE, Value::Number(data_type)) => weight.data_type = data_type,
                (WEIGHT_NAME, Value::Bytes(name_end)) => {
                    let length = name_end - self.at;
                    let read = self.input.by_ref().take(length).read_to_string(&mut name)?;
                    self.at += read as u64;
                }
                (WEIGHT_BYTES, Value::Bytes(bytes_end)) => {
                    (weight.offset, weight.bytes) = (self.at, bytes_end - self.at);
                    self.skip(value)?;
                }
                _ => self.skip(value)?,
            }
        }
        Ok((name, weight))
    }

    /// Moves to the end of a value that nobody reads.
    fn skip(&mut self, value: Value) -> io::Result<()> {
        if let Value::Bytes(end) = value {
            self.input.seek_relative((end - self.at) as i64)?;
            self.at = end;
        }
        Ok(())
    }

    /// A number in 7-bit groups, the lowest one first.
    fn number(&mut self) -> io::Result<u64> {
        let mut number = 0;
        for shift in (0..64).step_by(7) {
            let mut byte = [0];
            self.input.read_exact(&mut byte)?;
            self.at += 1;
            number |= u64::from(byte[0] & 0x7F) << shift;
            if byte[0] < 0x80 {
                return Ok(number);
            }
        }
        Err(invalid("the model file is damaged".to_owned()))
    }
}

fn invalid(message: String) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn number(mut value: u64) -> Vec<u8> {
        let mut bytes = Vec::new();
        while value >= 0x80 {
            bytes.push(value as u8 | 0x80);
            value >>= 7;
        }
        bytes.push(value as u8);
        bytes
    }

    fn bytes(field: u64, content: &[u8]) -> Vec<u8> {
        [
            number(field << 3 | 2),
            number(content.len() as u64),
            content.to_vec(),
        ]
        .concat()
    }

    /// A model with a weight of 2 × 3 values and the fields around it that real files have.
    fn model() -> Vec<u8> {
        let values = [1.5_f32, -2.0, 0.0, 3.25, 1e-9, -1e9].map(f32::to_le_bytes);
        let weight = [
            [number(WEIGHT_SHAPE << 3), number(2)].concat(),
            [number(WEIGHT_SHAPE << 3), number(3)].concat(),
            [number(WEIGHT_TYPE << 3), number(FLOAT)].concat(),
            bytes(WEIGHT_NAME, b"layer.weight"),
            bytes(WEIGHT_BYTES, values.as_flattened()),
        ];
        let graph = [
            bytes(1, &[0; 300]),
            bytes(GRAPH_WEIGHT, &weight.concat()),
            bytes(2, b"graph"),
        ];
        [
            [number(1 << 3), number(6)].concat(),
            bytes(2, b"exporter"),
            bytes(MODEL_GRAPH, &graph.concat()),
            bytes(8, &[1, 2, 3]),
        ]
        .concat()
    }

    fn open(name: &str, content: &[u8]) -> (io::Result<WeightFile>, PathBuf) {
        let name = format!("frigg-embed-{name}-{}.onnx", std::process::id());
        let path = std::env::temp_dir().join(name);
        std::fs::write(&path, content).expect("model should be written");
        (WeightFile::open(&path), path)
    }

    #[test]
    fn weight_file_finds_weights_by_name_and_checks_their_shape() {
        let (file, path) = open("good", &model());
        let file = file.expect("model should open");
        let values = file.read("layer.weight", &[2, 3]).expect("weight");
        assert_eq!(values, [1.5, -2.0, 0.0, 3.25, 1e-9, -1e9]);
        assert!(file.read("layer.weight", &[3, 2]).is_err());
        assert!(file.read("layer.bias", &[2, 3]).is_err());
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn weight_file_refuses_every_shorter_file() {
        let model = model();
        for length in 1..model.len() {
            let (file, path) = open("short", &model[..length]);
            let read = file.and_then(|file| file.read("layer.weight", &[2, 3]));
            // The last field is not needed, and the file may end before it.
            assert!(read.is_err() || length == model.len() - 5, "{length} bytes");
            let _ = std::fs::remove_file(path);
        }
    }
}
