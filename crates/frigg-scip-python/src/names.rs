//! Names of a project, and hashes that stay the same from run to run.

use std::borrow::Cow;
use std::hash::{Hash, Hasher};

use frigg_scip::{Key, stored};
use icu_normalizer::ComposingNormalizerBorrowed;

stored! {
    /// A name of the code. Equal texts have equal names in every file and every run.
    #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
    pub(crate) struct Name {
        text: frigg_scip::Name,
        /// It starts with `_`, so an import with a star leaves it out.
        pub is_hidden: bool,
        /// It starts with `__`, as the names do that Python itself gives a meaning.
        pub is_special: bool,
    }
}

impl Name {
    pub(crate) fn of(text: &str) -> Self {
        Self {
            text: frigg_scip::Name::of(text),
            is_hidden: text.starts_with('_'),
            is_special: text.starts_with("__"),
        }
    }

    /// Stands for what has no name. No code can write it.
    pub(crate) fn none() -> Self {
        Self::of("")
    }

    pub(crate) fn hash(self) -> u64 {
        number_of(&self.text)
    }
}

/// The name that Python reads. It takes letters for the same that only look different, such as `ﬁ`
/// for `fi`.
pub(crate) fn normalized(text: Cow<'_, str>) -> Cow<'_, str> {
    if text.is_ascii() {
        return text;
    }
    let nfkc = const { ComposingNormalizerBorrowed::new_nfkc() };
    Cow::Owned(nfkc.normalize(&text).into_owned())
}

/// Mixes values into 64 bits. They tell types and definitions apart, also between runs.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Mixer(u64);

impl Mixer {
    pub(crate) fn new(start: u64) -> Self {
        let mut mixer = Self(0x243f_6a88_85a3_08d3);
        mixer.number(start);
        mixer
    }

    pub(crate) fn number(&mut self, value: u64) {
        let mixed = u128::from(self.0 ^ value ^ 0xa076_1d64_78bd_642f) * 0xe703_7ed1_a0b4_28db;
        self.0 = (mixed as u64) ^ (mixed >> 64) as u64;
    }

    pub(crate) fn flag(&mut self, value: bool) {
        self.number(u64::from(value));
    }

    pub(crate) fn finish(mut self) -> u64 {
        self.number(0);
        self.0
    }
}

/// Everything that is hashed goes through the mixer.
impl Hasher for Mixer {
    fn write(&mut self, bytes: &[u8]) {
        for byte in bytes {
            self.number(u64::from(*byte));
        }
    }

    fn write_u64(&mut self, value: u64) {
        self.number(value);
    }

    fn finish(&self) -> u64 {
        Mixer::finish(*self)
    }
}

fn number_of(value: &impl Hash) -> u64 {
    let mut mixer = Mixer::new(1);
    value.hash(&mut mixer);
    Mixer::finish(mixer)
}

/// A number for something that has a symbol. It changes when the symbol does.
pub(crate) fn hash_key(key: Key) -> u64 {
    number_of(&key)
}
