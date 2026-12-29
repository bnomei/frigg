//! Names as numbers.

use frigg_scip::{Mixer, stored};

stored! {
    /// A name by its hash. The text is only kept where something is declared.
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
    pub struct Name {
        /// The upper 58 bits are the hash, and the others a [`Word`]. A project keeps millions.
        number: u64,
    }
}

const WORD_BITS: u32 = 6;
const _: () = assert!(WORDS.len() <= 1 << WORD_BITS);

macro_rules! words {
    ($($(#[$meta:meta])* $word:ident = $text:literal,)+) => {
        /// What the text of a name tells.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
        pub enum Word {
            Plain,
            /// Other packages can use it.
            Exported,
            $($(#[$meta])* $word,)+
        }

        const WORDS: &[Word] = &[Word::Plain, Word::Exported, $(Word::$word),+];

        fn known_word(text: &str) -> Option<Word> {
            Some(match text {
                $($text => Word::$word,)+
                _ => return None,
            })
        }
    };
}

words! {
    Missing = "",
    Blank = "_",
    /// The method of the type `error`.
    ErrorMethod = "Error",
    /// The first one that Go declares by itself, as all after it.
    Any = "any",
    Bool = "bool",
    Byte = "byte",
    Comparable = "comparable",
    Complex64 = "complex64",
    Complex128 = "complex128",
    ErrorType = "error",
    Float32 = "float32",
    Float64 = "float64",
    Int = "int",
    Int8 = "int8",
    Int16 = "int16",
    Int32 = "int32",
    Int64 = "int64",
    Rune = "rune",
    String = "string",
    Uint = "uint",
    Uint8 = "uint8",
    Uint16 = "uint16",
    Uint32 = "uint32",
    Uint64 = "uint64",
    Uintptr = "uintptr",
    True = "true",
    False = "false",
    Iota = "iota",
    Nil = "nil",
    Append = "append",
    Cap = "cap",
    Clear = "clear",
    Close = "close",
    Complex = "complex",
    Copy = "copy",
    Delete = "delete",
    Imag = "imag",
    Len = "len",
    Make = "make",
    Max = "max",
    Min = "min",
    New = "new",
    Panic = "panic",
    Print = "print",
    Println = "println",
    Real = "real",
    Recover = "recover",
}

impl Name {
    pub(crate) fn of(text: &str) -> Self {
        let is_exported = || text.chars().next().is_some_and(char::is_uppercase);
        let word = known_word(text).unwrap_or_else(|| match is_exported() {
            true => Word::Exported,
            false => Word::Plain,
        });
        let mut hash = Mixer::new(0);
        hash.bytes(text.as_bytes());
        Self {
            number: hash.finish() << WORD_BITS | word as u64,
        }
    }

    pub(crate) fn none() -> Self {
        Self::of("")
    }

    pub(crate) fn word(self) -> Word {
        // The number can come from a forged state.
        WORDS
            .get((self.number & ((1 << WORD_BITS) - 1)) as usize)
            .copied()
            .unwrap_or(Word::Plain)
    }

    /// Whether nothing can refer to it.
    pub(crate) fn is_blank(self) -> bool {
        matches!(self.word(), Word::Missing | Word::Blank)
    }

    pub(crate) fn is_exported(self) -> bool {
        matches!(self.word(), Word::Exported | Word::ErrorMethod)
    }

    pub(crate) fn is_predeclared(self) -> bool {
        self.word() >= Word::Any
    }
}
