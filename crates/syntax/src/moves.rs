//! Stable compaction of parser arrays using a bitmap and prefix counts.

/// Maps each live index to the number of live entries before it.
pub(crate) struct Moves {
    /// A bit for each entry in use.
    used: Vec<u64>,
    /// The number of used entries before those of each word of `used`.
    before: Vec<u32>,
}

impl Moves {
    /// For an array of `len` entries, none of them in use.
    pub(crate) fn new(len: usize) -> Self {
        Self {
            used: vec![0; len.div_ceil(64)],
            before: Vec::new(),
        }
    }

    /// Marks a whole record as live. Records must not overlap: a marked first
    /// entry means the entire record was already visited, so this returns `false`.
    pub(crate) fn keep(&mut self, first: u32, count: u32) -> bool {
        let (word, bit) = (first as usize / 64, first % 64);
        if self.used[word] >> bit & 1 != 0 {
            return false;
        }
        if bit + count <= 64 {
            self.used[word] |= u64::MAX >> (64 - count) << bit;
        } else {
            for entry in first..first + count {
                self.used[entry as usize / 64] |= 1 << (entry % 64);
            }
        }
        true
    }

    /// Finalizes prefix counts after all [`Moves::keep`] calls and before [`Moves::new_place`].
    pub(crate) fn count(&mut self) {
        let mut count = 0;
        let before = self.used.iter().map(|used| {
            let before = count;
            count += used.count_ones();
            before
        });
        self.before = before.collect();
    }

    #[inline]
    pub(crate) fn new_place(&self, place: u32) -> u32 {
        let (word, bit) = (place as usize / 64, place % 64);
        self.before[word] + (self.used[word] & ((1 << bit) - 1)).count_ones()
    }

    pub(crate) fn is_used(&self, place: u32) -> bool {
        self.used[place as usize / 64] >> (place % 64) & 1 != 0
    }

    /// The first used entry from `place` on.
    pub(crate) fn next_used(&self, place: u32) -> Option<u32> {
        let mut word = place as usize / 64;
        let mut used = self.used.get(word)? & u64::MAX << (place % 64);
        while used == 0 {
            word += 1;
            used = *self.used.get(word)?;
        }
        Some(word as u32 * 64 + used.trailing_zeros())
    }
}
