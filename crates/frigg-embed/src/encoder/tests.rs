//! The network with made-up weights, against the formulas of the papers in 64 bits.

use super::*;
use crate::kernels::tests::plain_gelu;

type Matrix = Vec<Vec<f64>>;

/// Weights that look random. A name always gives the same ones.
fn weights(name: &str, shape: &[usize]) -> Vec<f32> {
    let mut state = name.bytes().fold(7_u64, |state, byte| {
        (state ^ u64::from(byte)).wrapping_mul(0x9E37_79B9_7F4A_7C15)
    });
    let near = if name.ends_with("LayerNorm.weight") {
        1.0
    } else {
        0.0
    };
    (0..shape.iter().product())
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            near + (state >> 40) as f32 / (1 << 24) as f32 * 0.2 - 0.1
        })
        .collect()
}

fn matrix(name: &str, shape: [usize; 2]) -> Matrix {
    let row = |row: &[f32]| row.iter().map(|value| f64::from(*value)).collect();
    weights(name, &shape).chunks(shape[1]).map(row).collect()
}

fn vector(name: &str, length: usize) -> Vec<f64> {
    matrix(name, [1, length]).remove(0)
}

fn dense(state: &[f64], weights: &Matrix, bias: &[f64]) -> Vec<f64> {
    let mut out = bias.to_vec();
    for (value, weights) in state.iter().zip(weights) {
        for (out, weight) in out.iter_mut().zip(weights) {
            *out += value * weight;
        }
    }
    out
}

fn add_and_normalize(state: &mut Vec<f64>, other: &[f64], name: &str) {
    let sum = state.iter().zip(other).map(|(a, b)| a + b);
    let sum = sum.collect::<Vec<_>>();
    let mean = sum.iter().sum::<f64>() / WIDTH as f64;
    let variance = sum.iter().map(|v| (v - mean).powi(2)).sum::<f64>() / WIDTH as f64;
    let scale = vector(&format!("{name}.LayerNorm.weight"), WIDTH);
    let bias = vector(&format!("{name}.LayerNorm.bias"), WIDTH);
    *state = (0..WIDTH)
        .map(|at| (sum[at] - mean) / (variance + 1e-12).sqrt() * scale[at] + bias[at])
        .collect();
}

/// What each query sees of the values, for one head after the other.
fn attention(queries: &Matrix, keys: &Matrix, values: &Matrix) -> Matrix {
    let of_query = |query: &Vec<f64>| {
        let mut out = vec![0.0; WIDTH];
        for head in (0..WIDTH).step_by(HEAD).map(|start| start..start + HEAD) {
            let power = |key: &Vec<f64>| {
                let pairs = query[head.clone()].iter().zip(&key[head.clone()]);
                (pairs.map(|(a, b)| a * b).sum::<f64>() / (HEAD as f64).sqrt()).exp()
            };
            let powers = keys.iter().map(power).collect::<Vec<_>>();
            let sum = powers.iter().sum::<f64>();
            for (power, value) in powers.iter().zip(values) {
                for at in head.clone() {
                    out[at] += power / sum * value[at];
                }
            }
        }
        out
    };
    queries.iter().map(of_query).collect()
}

fn plain(text: &[u32]) -> Vec<f64> {
    let words = matrix("embeddings.word_embeddings.weight", [VOCABULARY, WIDTH]);
    let positions = matrix("embeddings.position_embeddings.weight", [POSITIONS, WIDTH]);
    let types = matrix("embeddings.token_type_embeddings.weight", [2, WIDTH]);
    let mut states = Matrix::new();
    for (id, position) in text.iter().zip(&positions) {
        let others = position.iter().zip(&types[0]).map(|(a, b)| a + b);
        let others = others.collect::<Vec<_>>();
        states.push(words[*id as usize].clone());
        add_and_normalize(states.last_mut().expect("state"), &others, "embeddings");
    }
    for layer in 0..LAYERS {
        let name = |part: &str| format!("encoder.layer.{layer}.{part}");
        let number = |offset| format!("onnx::MatMul_{}", 788 + 13 * layer + offset);
        let project = |states: &Matrix, offset, part: &str| -> Matrix {
            let weights = matrix(&number(offset), [WIDTH, WIDTH]);
            let bias = vector(&name(&format!("{part}.bias")), WIDTH);
            let project = |state: &Vec<f64>| dense(state, &weights, &bias);
            states.iter().map(project).collect()
        };
        let context = attention(
            &project(&states, 0, "attention.self.query"),
            &project(&states, 1, "attention.self.key"),
            &project(&states, 4, "attention.self.value"),
        );
        let context = project(&context, 10, "attention.output.dense");
        let widen = matrix(&number(11), [WIDTH, WIDER * WIDTH]);
        let widen_bias = vector(&name("intermediate.dense.bias"), WIDER * WIDTH);
        let narrow = matrix(&number(12), [WIDER * WIDTH, WIDTH]);
        let narrow_bias = vector(&name("output.dense.bias"), WIDTH);
        for (state, context) in states.iter_mut().zip(&context) {
            add_and_normalize(state, context, &name("attention.output"));
            let wide = dense(state, &widen, &widen_bias);
            let wide = wide.into_iter().map(plain_gelu).collect::<Vec<_>>();
            add_and_normalize(state, &dense(&wide, &narrow, &narrow_bias), &name("output"));
        }
    }
    let sum = |at| states.iter().map(|state| state[at]).sum::<f64>();
    let mean = (0..WIDTH).map(sum).collect::<Vec<_>>();
    let length = mean.iter().map(|value| value * value).sum::<f64>().sqrt();
    mean.iter().map(|value| value / length).collect()
}

/// The lengths take both ways through the network, and put several texts into one block and one
/// text into several.
#[test]
fn encoder_agrees_with_the_plain_formulas_in_every_batch() {
    let text = |length: u32, seed: u32| -> Vec<u32> {
        let id = |at| (at * at * 31 + seed) % VOCABULARY as u32;
        (0..length).map(id).collect()
    };
    let texts = [
        text(1, 5),
        text(7, 1),
        text(150, 2),
        text(33, 3),
        text(90, 4),
    ];
    let expected = texts.iter().map(|text| plain(text)).collect::<Vec<_>>();
    for kernels in Kernels::supported() {
        let read = |name: &str, shape: &[usize]| Ok(weights(name, shape));
        let encoder = Arc::new(Encoder::load(kernels, &read).expect("weights should load"));
        let together = encoder.encode(&texts);
        for ((text, vector), expected) in texts.iter().zip(&together).zip(&expected) {
            for (value, expected) in vector.iter().zip(expected) {
                let difference = (f64::from(*value) - expected).abs();
                assert!(difference < 2e-6, "{difference} with {} ids", text.len());
            }
            // Bit for bit: a vector must not depend on what else is embedded with it.
            assert_eq!(&encoder.encode(std::slice::from_ref(text))[0], vector);
        }
    }
}
