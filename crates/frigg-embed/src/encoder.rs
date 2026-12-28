//! The network of all-MiniLM-L6-v2: BERT with 6 layers, 12 attention heads and vectors of 384.
//!
//! Written from the BERT and MiniLM papers and the settings in the model's `config.json`. Two
//! things make it fast. Texts of a batch are laid one after the other instead of being padded to
//! the longest, so nothing is computed that does not count. And all threads share one step at a
//! time, each taking the next [`BLOCK`] rows, so a long text does not hold up a batch.

use std::io;
use std::ops::{Deref, DerefMut, Range};
use std::sync::{Arc, PoisonError, RwLock, RwLockReadGuard, RwLockWriteGuard};

use rayon::prelude::*;

use crate::kernels::{Kernels, Rows};
use crate::team;

/// Values of the vector that represents one id.
pub(crate) const WIDTH: usize = 384;
pub(crate) const VOCABULARY: usize = 30522;
pub(crate) const POSITIONS: usize = 512;
const LAYERS: usize = 6;
const HEADS: usize = 12;
const HEAD: usize = WIDTH / HEADS;
/// The middle of the feed-forward part is this many times wider.
const WIDER: usize = 4;
/// Query, key and value of one id lie beside each other.
const ATTENTION: usize = 3 * WIDTH;

pub(crate) struct Encoder {
    kernels: Kernels,
    words: Vec<f32>,
    positions: Vec<f32>,
    norm: Norm,
    layers: Vec<Layer>,
}

/// Every matrix of a layer is cut into squares of `WIDTH`, so one shape is enough.
struct Layer {
    /// To query, key and value.
    attention: [Square; 3],
    context: Square,
    context_norm: Norm,
    widen: [Square; WIDER],
    narrow: [Square; WIDER],
    narrow_bias: Vec<f32>,
    narrow_norm: Norm,
}

struct Square {
    /// `WIDTH` rows of `WIDTH` values in panels. See [`Kernels::multiply`].
    weights: Aligned,
    bias: Vec<f32>,
}

struct Norm {
    scale: Vec<f32>,
    bias: Vec<f32>,
}

/// Rows of a group of texts, for each thread. With fewer, threads wait for each other more often.
const GROUP_PER_THREAD: usize = 512;
/// Rows that one thread handles before it takes the next ones, if there are enough. A multiple of
/// the rows of every matrix kernel that runs on the thread's own core.
const BLOCK: usize = 84;
/// With fewer rows for each thread, sharing the columns is faster.
const FEW_ROWS: usize = 5;

/// The rows of one text among those of its group.
type Text = Range<usize>;
type Read<'a> = dyn Fn(&str, &[usize]) -> io::Result<Vec<f32>> + Sync + 'a;

impl Encoder {
    /// `read` returns the weight with this name in the model file, which must have this shape.
    pub(crate) fn load(kernels: Kernels, read: &Read) -> io::Result<Self> {
        let mut positions = read("embeddings.position_embeddings.weight", &[POSITIONS, WIDTH])?;
        // Every text is a first sentence, so its type is always 0.
        let types = read("embeddings.token_type_embeddings.weight", &[2, WIDTH])?;
        for position in positions.as_chunks_mut::<WIDTH>().0 {
            for (value, of_type) in position.iter_mut().zip(&types) {
                *value += of_type;
            }
        }
        let (words, layers) = rayon::join(
            || read("embeddings.word_embeddings.weight", &[VOCABULARY, WIDTH]),
            || {
                (0..LAYERS)
                    .into_par_iter()
                    .map(|layer| Layer::load(read, layer, kernels.panel))
                    .collect::<io::Result<Vec<_>>>()
            },
        );
        Ok(Self {
            kernels,
            words: words?,
            positions,
            norm: Norm::load(read, "embeddings.LayerNorm")?,
            layers: layers?,
        })
    }

    /// One vector of length 1 for each text. No text is empty or longer than `POSITIONS`.
    pub(crate) fn encode(self: &Arc<Self>, texts: &[Vec<u32>]) -> Vec<Vec<f32>> {
        // Bounds the memory: a row takes 11 KB while its group is encoded.
        let most = GROUP_PER_THREAD * rayon::current_num_threads();
        let mut vectors = Vec::with_capacity(texts.len());
        let mut rest = texts;
        while !rest.is_empty() {
            let mut rows = 0;
            let fitting = rest.iter().take_while(|text| {
                rows += text.len();
                rows <= most
            });
            let (group, others) = rest.split_at(fitting.count().max(1));
            vectors.extend(self.encode_group(group));
            rest = others;
        }
        vectors
    }

    fn encode_group(self: &Arc<Self>, texts: &[Vec<u32>]) -> Vec<Vec<f32>> {
        let mut end = 0;
        let ranges = texts
            .iter()
            .map(|text| {
                let start = end;
                end += text.len();
                start..end
            })
            .collect::<Arc<[Text]>>();
        let ids = texts
            .iter()
            .flat_map(|text| text.iter().copied().enumerate())
            .collect::<Vec<_>>();
        let threads = rayon::current_num_threads();
        let share = end.div_ceil(threads);
        let states = if self.kernels.one_for_all_cores {
            // The rows of a tile, so that no thread wastes the time of the unit.
            let tile = self.kernels.panel;
            let block = share.next_multiple_of(tile).min(4 * tile);
            self.run_by_rows(ids, Arc::clone(&ranges), block)
        } else if end < FEW_ROWS * threads {
            self.run_by_columns(&ids, Arc::clone(&ranges))
        } else {
            self.run_by_rows(ids, Arc::clone(&ranges), share.min(BLOCK))
        };
        ranges
            .iter()
            .map(|text| mean_direction(text.clone().map(|row| states.row(row))))
            .collect()
    }

    /// Sets `states` to what the first layer reads: the words and their positions.
    fn look_up(&self, ids: &[(usize, u32)], states: &mut [f32]) {
        for ((position, id), state) in ids.iter().zip(states.as_chunks_mut::<WIDTH>().0) {
            state.copy_from_slice(row(&self.words, *id as usize));
            self.norm
                .add(&self.kernels, state, row(&self.positions, *position));
        }
    }

    /// Runs all layers. The threads share the rows in blocks, and wait once for each layer.
    fn run_by_rows(
        self: &Arc<Self>,
        ids: Vec<(usize, u32)>,
        texts: Arc<[Text]>,
        block: usize,
    ) -> Arc<Table<WIDTH>> {
        let table = Arc::new(Table::<WIDTH>::new(ids.len(), block));
        let (encoder, states) = (Arc::clone(self), Arc::clone(&table));
        // Each layer reads one of these while the threads fill the other one for the next layer.
        let attention = [(); 2].map(|()| Table::<ATTENTION>::new(ids.len(), block));
        let blocks = states.blocks.len();
        team::run(blocks, 1 + LAYERS, move |mut member| {
            let kernels = &encoder.kernels;
            let mut scratch = Scratch::default();
            member.share(blocks, |at| {
                let states = &mut write(&states.blocks[at]);
                encoder.look_up(&ids[at * block..][..states.len() / WIDTH], states);
                encoder.layers[0].prepare_attention(
                    kernels,
                    states,
                    &mut write(&attention[0].blocks[at]),
                );
            });
            for (number, layer) in encoder.layers.iter().enumerate() {
                member.share(blocks, |at| {
                    let states = &mut write(&states.blocks[at]);
                    let rows = at * block..at * block + states.len() / WIDTH;
                    attend(kernels, &attention[number % 2], &texts, rows, &mut scratch);
                    layer.update(kernels, states, &mut scratch);
                    if let Some(following) = encoder.layers.get(number + 1) {
                        let next = &attention[(number + 1) % 2].blocks[at];
                        following.prepare_attention(kernels, states, &mut write(next));
                    }
                });
            }
        });
        table
    }

    /// Runs all layers for a few rows, such as a search query. The threads share the columns of
    /// each product in panels.
    fn run_by_columns(
        self: &Arc<Self>,
        ids: &[(usize, u32)],
        texts: Arc<[Text]>,
    ) -> Arc<Table<WIDTH>> {
        let (rows, panel) = (ids.len(), self.kernels.panel);
        let panels = |width: usize| {
            (0..width / panel)
                .map(|_| RwLock::new(Aligned::zeros(rows * panel)))
                .collect::<Vec<_>>()
        };
        let table = Arc::new(Table::<WIDTH>::new(rows, rows));
        let attention = Table::<ATTENTION>::new(rows, rows);
        let context = RwLock::new(Aligned::default());
        let [projected, wide, out] = [ATTENTION, WIDER * WIDTH, WIDTH].map(panels);
        self.look_up(ids, &mut write(&table.blocks[0]));
        let (encoder, shared) = (Arc::clone(self), Arc::clone(&table));
        team::run(WIDTH / panel, 7 * LAYERS, move |mut member| {
            let (kernels, states) = (&encoder.kernels, &shared.blocks[0]);
            let mut scratch = Scratch::default();
            for layer in &encoder.layers {
                member.share(projected.len(), |at| {
                    let out = &mut write(&projected[at]);
                    Square::panel(&layer.attention, kernels, at, &read(states), out);
                });
                member.share(1, |_| {
                    from_panels::<ATTENTION>(&projected, &mut write(&attention.blocks[0]));
                    attend(kernels, &attention, &texts, 0..rows, &mut scratch);
                    std::mem::swap(&mut *write(&context), &mut scratch.context);
                });
                member.share(out.len(), |at| {
                    let squares = std::slice::from_ref(&layer.context);
                    Square::panel(squares, kernels, at, &read(&context), &mut write(&out[at]));
                });
                member.share(1, |_| {
                    let sums = scratch.out.resize(rows * WIDTH);
                    from_panels::<WIDTH>(&out, sums);
                    layer
                        .context_norm
                        .add_rows(kernels, &mut write(states), sums);
                });
                member.share(wide.len(), |at| {
                    let out = &mut write(&wide[at]);
                    Square::panel(&layer.widen, kernels, at, &read(states), out);
                    kernels.gelu(out);
                });
                member.share(out.len(), |at| {
                    let out = &mut write(&out[at]);
                    fill_rows(out, &layer.narrow_bias[at * panel..][..panel]);
                    for (from, wide) in wide.iter().enumerate() {
                        let square = &layer.narrow[from * panel / WIDTH];
                        let start = (at * WIDTH + from * panel % WIDTH) * panel;
                        let left = Rows {
                            values: &read(wide),
                            stride: panel,
                        };
                        let weights = &square.weights[start..][..panel * panel];
                        kernels.multiply(rows, panel, left, weights, out, panel);
                    }
                });
                member.share(1, |_| {
                    let sums = scratch.out.resize(rows * WIDTH);
                    from_panels::<WIDTH>(&out, sums);
                    layer
                        .narrow_norm
                        .add_rows(kernels, &mut write(states), sums);
                });
            }
        });
        table
    }
}

/// Rows of `N` values in blocks, so that threads can write some while others read.
struct Table<const N: usize> {
    /// Rows in every block but the last.
    block: usize,
    blocks: Vec<RwLock<Aligned>>,
}

impl<const N: usize> Table<N> {
    fn new(rows: usize, block: usize) -> Self {
        let blocks = (0..rows)
            .step_by(block)
            .map(|start| RwLock::new(Aligned::zeros(block.min(rows - start) * N)))
            .collect();
        Self { block, blocks }
    }

    fn row(&self, number: usize) -> [f32; N] {
        let block = read(&self.blocks[number / self.block]);
        block.as_chunks().0[number % self.block]
    }
}

/// The steps of a team keep readers and writers apart, so nobody waits here. After a panic the
/// values do not matter, because the team passes it on.
fn read(values: &RwLock<Aligned>) -> RwLockReadGuard<'_, Aligned> {
    values.read().unwrap_or_else(PoisonError::into_inner)
}

fn write(values: &RwLock<Aligned>) -> RwLockWriteGuard<'_, Aligned> {
    values.write().unwrap_or_else(PoisonError::into_inner)
}

/// Lays panels of columns beside each other, as rows of `N` values.
fn from_panels<const N: usize>(panels: &[RwLock<Aligned>], rows: &mut [f32]) {
    let panel = N / panels.len();
    for (at, values) in panels.iter().enumerate() {
        let values = read(values);
        let rows = rows.as_chunks_mut::<N>().0;
        for (row, values) in rows.iter_mut().zip(values.chunks_exact(panel)) {
            row[at * panel..][..panel].copy_from_slice(values);
        }
    }
}

/// Memory that one thread uses again for each block.
#[derive(Default)]
struct Scratch {
    keys: Aligned,
    values: Aligned,
    scores: Aligned,
    context: Aligned,
    wide: Aligned,
    out: Aligned,
}

impl Layer {
    fn load(read: &Read, layer: usize, panel: usize) -> io::Result<Self> {
        // The exporter numbered the matrices and named everything else.
        let matrix = |offset: usize, shape: [usize; 2]| {
            read(
                &format!("onnx::MatMul_{}", 788 + 13 * layer + offset),
                &shape,
            )
        };
        let name = |part: &str| format!("encoder.layer.{layer}.{part}");
        let bias = |part: &str, length| read(&name(&format!("{part}.bias")), &[length]);
        let square = |offset, part: &str| {
            let weights = matrix(offset, [WIDTH, WIDTH])?;
            io::Result::Ok(Square::new(&weights, WIDTH, panel, bias(part, WIDTH)?))
        };
        let widen = matrix(11, [WIDTH, WIDER * WIDTH])?;
        let widen_bias = bias("intermediate.dense", WIDER * WIDTH)?;
        let narrow = matrix(12, [WIDER * WIDTH, WIDTH])?;
        Ok(Self {
            attention: [
                square(0, "attention.self.query")?,
                square(1, "attention.self.key")?,
                square(4, "attention.self.value")?,
            ],
            context: square(10, "attention.output.dense")?,
            context_norm: Norm::load(read, &name("attention.output.LayerNorm"))?,
            widen: std::array::from_fn(|part| {
                let bias = row(&widen_bias, part).to_vec();
                Square::new(&widen[part * WIDTH..], WIDER * WIDTH, panel, bias)
            }),
            narrow: std::array::from_fn(|part| {
                Square::new(&narrow[part * WIDTH * WIDTH..], WIDTH, panel, Vec::new())
            }),
            narrow_bias: bias("output.dense", WIDTH)?,
            narrow_norm: Norm::load(read, &name("output.LayerNorm"))?,
        })
    }

    /// Computes query, key and value of every row of `states`.
    fn prepare_attention(&self, kernels: &Kernels, states: &[f32], attention: &mut [f32]) {
        for (part, square) in self.attention.iter().enumerate() {
            let out = &mut attention[part * WIDTH..];
            for row in out.chunks_mut(ATTENTION) {
                row[..WIDTH].copy_from_slice(&square.bias);
            }
            square.multiply(kernels, states, out, ATTENTION);
        }
    }

    /// Turns `states` into the output of the layer. `scratch.context` is what [`attend`] left.
    fn update(&self, kernels: &Kernels, states: &mut [f32], scratch: &mut Scratch) {
        let out = scratch.out.resize(states.len());
        fill_rows(out, &self.context.bias);
        self.context.multiply(kernels, &scratch.context, out, WIDTH);
        self.context_norm.add_rows(kernels, states, out);

        fill_rows(out, &self.narrow_bias);
        let wide = scratch.wide.resize(states.len());
        for (widen, narrow) in self.widen.iter().zip(&self.narrow) {
            fill_rows(wide, &widen.bias);
            widen.multiply(kernels, states, wide, WIDTH);
            kernels.gelu(wide);
            narrow.multiply(kernels, wide, out, WIDTH);
        }
        self.narrow_norm.add_rows(kernels, states, out);
    }
}

/// Fills `scratch.context`: for each of `rows` and each head, the values of all rows of the same
/// text, weighted by how well their keys match the query of the row.
fn attend(
    kernels: &Kernels,
    attention: &Table<ATTENTION>,
    texts: &[Text],
    rows: Range<usize>,
    scratch: &mut Scratch,
) {
    let panel = kernels.panel;
    let context = scratch.context.resize(rows.len() * WIDTH);
    context.fill(0.0);
    let block = attention.block;
    let own = read(&attention.blocks[rows.start / block]);
    let first = texts.partition_point(|text| text.end <= rows.start);
    for text in texts[first..]
        .iter()
        .take_while(|text| text.start < rows.end)
    {
        let blocks = attention.blocks[text.start / block..text.end.div_ceil(block)]
            .iter()
            .map(read)
            .collect::<Vec<_>>();
        let of_text = blocks
            .iter()
            .flat_map(|block| block.as_chunks::<ATTENTION>().0)
            .skip(text.start % block)
            .take(text.len());
        let length = text.len();
        let padded = length.next_multiple_of(panel);
        let asking = rows.start.max(text.start)..rows.end.min(text.end);
        let keys = scratch.keys.resize(padded * HEAD);
        let values = scratch.values.resize(length * HEAD);
        let scores = scratch.scores.resize(asking.len() * padded);
        for head in (0..WIDTH).step_by(HEAD) {
            for (number, row) in of_text.clone().enumerate() {
                let start = number / panel * panel * HEAD + number % panel;
                for (at, key) in row[WIDTH + head..][..HEAD].iter().enumerate() {
                    keys[start + at * panel] = *key;
                }
                for (at, value) in row[2 * WIDTH + head..][..HEAD]
                    .chunks_exact(panel)
                    .enumerate()
                {
                    values[(at * length + number) * panel..][..panel].copy_from_slice(value);
                }
            }
            let queries = Rows {
                values: &own[(asking.start - rows.start) * ATTENTION + head..],
                stride: ATTENTION,
            };
            scores.fill(0.0);
            kernels.multiply(asking.len(), HEAD, queries, keys, scores, padded);
            for row in scores.chunks_exact_mut(padded) {
                row[length..].fill(f32::MIN);
                kernels.softmax(row, (HEAD as f32).sqrt().recip());
            }
            let weights = Rows {
                values: scores,
                stride: padded,
            };
            let out = &mut context[(asking.start - rows.start) * WIDTH + head..];
            kernels.multiply(asking.len(), length, weights, values, out, WIDTH);
        }
    }
}

impl Square {
    /// Takes `WIDTH` rows of `WIDTH` values that lie `stride` apart.
    fn new(values: &[f32], stride: usize, panel: usize, bias: Vec<f32>) -> Self {
        let mut weights = Aligned::zeros(WIDTH * WIDTH);
        for (from, row) in values.chunks(stride).take(WIDTH).enumerate() {
            for (at, part) in row[..WIDTH].chunks_exact(panel).enumerate() {
                weights[(at * WIDTH + from) * panel..][..panel].copy_from_slice(part);
            }
        }
        Self { weights, bias }
    }

    /// Multiplies `left` with several squares beside each other. `out` gets panel `at` of the result.
    fn panel(squares: &[Self], kernels: &Kernels, at: usize, left: &[f32], out: &mut [f32]) {
        let panel = kernels.panel;
        let (square, at) = (&squares[at * panel / WIDTH], at % (WIDTH / panel));
        fill_rows(out, &square.bias[at * panel..][..panel]);
        let rows = Rows {
            values: left,
            stride: WIDTH,
        };
        let weights = &square.weights[at * panel * WIDTH..][..panel * WIDTH];
        kernels.multiply(left.len() / WIDTH, WIDTH, rows, weights, out, panel);
    }

    /// Adds the product of all rows of `left` and this matrix to `out`.
    fn multiply(&self, kernels: &Kernels, left: &[f32], out: &mut [f32], out_stride: usize) {
        let rows = left.len() / WIDTH;
        let left = Rows {
            values: left,
            stride: WIDTH,
        };
        kernels.multiply(rows, WIDTH, left, &self.weights, out, out_stride);
    }
}

impl Norm {
    fn load(read: &Read, name: &str) -> io::Result<Self> {
        Ok(Self {
            scale: read(&format!("{name}.weight"), &[WIDTH])?,
            bias: read(&format!("{name}.bias"), &[WIDTH])?,
        })
    }

    fn add(&self, kernels: &Kernels, state: &mut [f32], other: &[f32]) {
        kernels.add_and_normalize(state, other, &self.scale, &self.bias);
    }

    fn add_rows(&self, kernels: &Kernels, states: &mut [f32], others: &[f32]) {
        let states = states.as_chunks_mut::<WIDTH>().0;
        for (state, other) in states.iter_mut().zip(others.as_chunks::<WIDTH>().0) {
            self.add(kernels, state, other);
        }
    }
}

fn row(rows: &[f32], number: usize) -> &[f32] {
    &rows[number * WIDTH..][..WIDTH]
}

fn fill_rows(rows: &mut [f32], with: &[f32]) {
    for row in rows.chunks_exact_mut(with.len()) {
        row.copy_from_slice(with);
    }
}

/// The mean of the rows, scaled to length 1.
fn mean_direction(rows: impl Iterator<Item = [f32; WIDTH]>) -> Vec<f32> {
    let mut sum = vec![0.0_f32; WIDTH];
    for row in rows {
        for (sum, value) in sum.iter_mut().zip(row) {
            *sum += value;
        }
    }
    let length = sum.iter().map(|value| value * value).sum::<f32>().sqrt();
    for value in &mut sum {
        *value /= length;
    }
    sum
}

/// Floats that start at a cache line, so that no vector load crosses one.
#[derive(Default)]
struct Aligned {
    values: Vec<f32>,
    start: usize,
    length: usize,
}

impl Aligned {
    const LINE: usize = 64;

    fn zeros(length: usize) -> Self {
        let values = vec![0.0; length + Self::LINE / size_of::<f32>()];
        let start = values.as_ptr().align_offset(Self::LINE);
        Self {
            values,
            start,
            length,
        }
    }

    /// Makes room for `length` values, which keep whatever they were.
    fn resize(&mut self, length: usize) -> &mut [f32] {
        if self.start + length > self.values.len() {
            *self = Self::zeros(length);
        }
        self.length = length;
        self
    }
}

impl Deref for Aligned {
    type Target = [f32];

    fn deref(&self) -> &[f32] {
        &self.values[self.start..][..self.length]
    }
}

impl DerefMut for Aligned {
    fn deref_mut(&mut self) -> &mut [f32] {
        &mut self.values[self.start..][..self.length]
    }
}

#[cfg(test)]
mod tests;
