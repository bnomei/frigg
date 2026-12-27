//! WordPiece tokenizer of the local embedding model.
//!
//! Written from the model's `tokenizer.json`, the public description of BERT's tokenization and
//! the ids that the `tokenizers` crate gave for test inputs. A stored index is only comparable to
//! a query when both were cut into the same ids, so the character classes are fixed to the Unicode
//! versions that produced the existing indexes.

use std::collections::HashMap;
use std::sync::LazyLock;

use icu_normalizer::{DecomposingNormalizer, DecomposingNormalizerBorrowed};
use regex::Regex;
use serde_json::Value;

/// The model has no positions beyond this one.
const MAX_POSITIONS: u64 = 512;
/// A longer word becomes one `[UNK]`.
const MAX_WORD_CHARS: usize = 100;
/// Fills the ids of a batch up to its longest text.
pub(super) const PADDING: u32 = 0;
const UNKNOWN: u32 = 100;
const START: u32 = 101;
const END: u32 = 102;
const MASK: u32 = 103;
const CONTINUATION: &str = "##";

/// Everything in `tokenizer.json` that decides the ids, besides the vocabulary. The code below
/// implements these values.
const SETTINGS: &str = r###"{
  "version": "1.0",
  "added_tokens": [
    {"id": 0, "content": "[PAD]", "single_word": false, "lstrip": false, "rstrip": false, "normalized": false, "special": true},
    {"id": 100, "content": "[UNK]", "single_word": false, "lstrip": false, "rstrip": false, "normalized": false, "special": true},
    {"id": 101, "content": "[CLS]", "single_word": false, "lstrip": false, "rstrip": false, "normalized": false, "special": true},
    {"id": 102, "content": "[SEP]", "single_word": false, "lstrip": false, "rstrip": false, "normalized": false, "special": true},
    {"id": 103, "content": "[MASK]", "single_word": false, "lstrip": false, "rstrip": false, "normalized": false, "special": true}
  ],
  "normalizer": {
    "type": "BertNormalizer", "clean_text": true, "handle_chinese_chars": true,
    "strip_accents": null, "lowercase": true
  },
  "pre_tokenizer": {"type": "BertPreTokenizer"},
  "post_processor": {
    "type": "TemplateProcessing",
    "single": [
      {"SpecialToken": {"id": "[CLS]", "type_id": 0}},
      {"Sequence": {"id": "A", "type_id": 0}},
      {"SpecialToken": {"id": "[SEP]", "type_id": 0}}
    ],
    "pair": [
      {"SpecialToken": {"id": "[CLS]", "type_id": 0}},
      {"Sequence": {"id": "A", "type_id": 0}},
      {"SpecialToken": {"id": "[SEP]", "type_id": 0}},
      {"Sequence": {"id": "B", "type_id": 1}},
      {"SpecialToken": {"id": "[SEP]", "type_id": 1}}
    ],
    "special_tokens": {
      "[CLS]": {"id": "[CLS]", "ids": [101], "tokens": ["[CLS]"]},
      "[SEP]": {"id": "[SEP]", "ids": [102], "tokens": ["[SEP]"]}
    }
  },
  "decoder": {"type": "WordPiece", "prefix": "##", "cleanup": true},
  "model": {
    "type": "WordPiece", "unk_token": "[UNK]", "continuing_subword_prefix": "##",
    "max_input_chars_per_word": 100
  }
}"###;

/// Special tokens keep their meaning when they appear in a text, but only in this spelling.
static SPECIAL_TOKEN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\[(?:PAD|UNK|CLS|SEP|MASK)\]").expect("special tokens should compile")
});

/// Control, format, private and accent characters as Unicode 8.0 classified them.
///
/// The single characters are those whose category changed after 8.0.
static REMOVED: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"^[[[\p{Cc}\p{Cf}\p{Co}\p{Mn}&&\p{age:8.0}]\x{FFFD}\x{1734}\x{1171E}]--\x{1885}\x{1886}\x{A9BD}\x{111C9}]$",
    )
    .expect("removed characters should compile")
});

/// Punctuation as Unicode 16.0 classified it.
static PUNCTUATION: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[\p{P}&&\p{age:16.0}]$").expect("punctuation should compile"));

const NFD: DecomposingNormalizerBorrowed<'static> = DecomposingNormalizer::new_nfd();

/// Turns text into the ids of the local model's vocabulary.
pub(super) struct LocalTokenizer {
    /// Pieces that start a word.
    first: HashMap<Box<str>, u32>,
    /// Pieces that continue a word, without their `##`.
    next: HashMap<Box<str>, u32>,
    longest_piece: usize,
    /// Longest id sequence, with `[CLS]` and `[SEP]`. The rest of a text is not embedded.
    max_ids: usize,
}

impl LocalTokenizer {
    /// Reads the content of `tokenizer.json` and `tokenizer_config.json`.
    ///
    /// The published versions of the model cut texts after 512 or 256 ids, and stored vectors
    /// depend on it. Only `model_max_length` counts. The truncation and padding in
    /// `tokenizer.json` also differ between those versions, but were never applied.
    pub(super) fn from_json(json: &str, config: &str) -> Result<Self, String> {
        let read = |error: serde_json::Error| format!("failed to read tokenizer.json: {error}");
        let max_ids = serde_json::from_str::<Value>(config)
            .map_err(|error| format!("failed to read tokenizer_config.json: {error}"))?
            .get("model_max_length")
            .and_then(Value::as_u64)
            .filter(|length| *length > 2)
            .ok_or("tokenizer_config.json has no usable model_max_length")?
            .min(MAX_POSITIONS) as usize;
        let mut settings: Value = serde_json::from_str(json).map_err(read)?;
        if let Some(settings) = settings.as_object_mut() {
            settings.remove("truncation");
            settings.remove("padding");
        }
        let vocabulary = settings
            .get_mut("model")
            .and_then(Value::as_object_mut)
            .and_then(|model| model.remove("vocab"))
            .ok_or("tokenizer.json has no vocabulary")?;
        if settings != serde_json::from_str::<Value>(SETTINGS).map_err(read)? {
            return Err(
                "tokenizer.json has settings that this version does not support".to_owned(),
            );
        }
        let vocabulary: HashMap<Box<str>, u32> =
            serde_json::from_value(vocabulary).map_err(read)?;

        let longest_piece = vocabulary
            .keys()
            .map(|piece| piece.len())
            .max()
            .unwrap_or(0);
        let (mut first, mut next) = (HashMap::new(), HashMap::new());
        for (piece, id) in vocabulary {
            match piece.strip_prefix(CONTINUATION) {
                Some(piece) => next.insert(piece.into(), id),
                None => first.insert(piece, id),
            };
        }
        Ok(Self {
            first,
            next,
            longest_piece,
            max_ids,
        })
    }

    /// The ids of `text`, from `[CLS]` to `[SEP]`.
    pub(super) fn encode(&self, text: &str) -> Vec<u32> {
        let mut ids = vec![START];
        let mut rest = text;
        while ids.len() < self.max_ids - 1 {
            let Some(special) = SPECIAL_TOKEN.find(rest) else {
                self.encode_text(rest, &mut ids);
                break;
            };
            self.encode_text(&rest[..special.start()], &mut ids);
            ids.push(match special.as_str() {
                "[PAD]" => PADDING,
                "[UNK]" => UNKNOWN,
                "[CLS]" => START,
                "[SEP]" => END,
                _ => MASK,
            });
            rest = &rest[special.end()..];
        }
        ids.truncate(self.max_ids - 1);
        ids.push(END);
        ids
    }

    /// Appends the ids of a text without special tokens, and stops once `ids` is full.
    fn encode_text(&self, text: &str, ids: &mut Vec<u32>) {
        let mut word = String::new();
        for character in text.chars() {
            if ids.len() >= self.max_ids - 1 {
                return;
            }
            match character {
                'a'..='z' | '0'..='9' => word.push(character),
                'A'..='Z' => word.push(character.to_ascii_lowercase()),
                ' ' | '\t' | '\n' | '\r' => self.end_word(&mut word, ids),
                _ if character.is_ascii_control() => {}
                _ if character.is_ascii() => self.push_alone(character, &mut word, ids),
                _ if is_removed(character) => {}
                _ if character.is_whitespace() => self.end_word(&mut word, ids),
                _ => {
                    let alone = is_ideograph(character);
                    if alone {
                        self.end_word(&mut word, ids);
                    }
                    for part in NFD
                        .normalize_iter(std::iter::once(character))
                        .filter(|part| !is_removed(*part))
                        .flat_map(char::to_lowercase)
                    {
                        if is_punctuation(part) {
                            self.push_alone(part, &mut word, ids);
                        } else {
                            word.push(part);
                        }
                    }
                    if alone {
                        self.end_word(&mut word, ids);
                    }
                }
            }
        }
        self.end_word(&mut word, ids);
    }

    fn push_alone(&self, character: char, word: &mut String, ids: &mut Vec<u32>) {
        self.end_word(word, ids);
        word.push(character);
        self.end_word(word, ids);
    }

    /// Appends the longest pieces that spell `word`, or `[UNK]`, and clears it.
    fn end_word(&self, word: &mut String, ids: &mut Vec<u32>) {
        let before = ids.len();
        let mut rest = word.as_str();
        if rest.chars().nth(MAX_WORD_CHARS).is_some() {
            ids.push(UNKNOWN);
            rest = "";
        }
        while !rest.is_empty() {
            let pieces = if ids.len() == before {
                &self.first
            } else {
                &self.next
            };
            let longest = rest.floor_char_boundary(self.longest_piece);
            let piece = rest[..longest]
                .char_indices()
                .rev()
                .map(|(at, character)| at + character.len_utf8())
                .find_map(|end| pieces.get(&rest[..end]).map(|id| (end, *id)));
            let Some((end, id)) = piece else {
                ids.truncate(before);
                ids.push(UNKNOWN);
                break;
            };
            ids.push(id);
            rest = &rest[end..];
        }
        word.clear();
    }
}

fn is_removed(character: char) -> bool {
    REMOVED.is_match(character.encode_utf8(&mut [0; 4]))
}

fn is_punctuation(character: char) -> bool {
    character.is_ascii_punctuation()
        || (!character.is_ascii() && PUNCTUATION.is_match(character.encode_utf8(&mut [0; 4])))
}

/// Chinese characters, each of which is a word of its own.
///
/// U+2B820 to U+2B91F belong to the same block but were never treated as such.
fn is_ideograph(character: char) -> bool {
    matches!(
        character,
        '\u{3400}'..='\u{4DBF}'
            | '\u{4E00}'..='\u{9FFF}'
            | '\u{F900}'..='\u{FAFF}'
            | '\u{20000}'..='\u{2A6DF}'
            | '\u{2A700}'..='\u{2B81F}'
            | '\u{2B920}'..='\u{2CEAF}'
            | '\u{2F800}'..='\u{2FA1F}'
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A vocabulary of 104 pieces: ASCII characters, five other pieces and the special tokens.
    fn small_tokenizer_json() -> String {
        let letters = ('a'..='z').map(String::from);
        let vocabulary = std::iter::once("[PAD]".to_owned())
            .chain(letters.clone())
            .chain(letters.map(|letter| format!("##{letter}")))
            .chain(('0'..='9').map(String::from))
            .chain(
                ('!'..='~')
                    .filter(char::is_ascii_punctuation)
                    .map(String::from),
            )
            .chain(["the", "##ing", "\u{1100}", "##\u{1161}", "\u{4E2D}"].map(str::to_owned))
            .chain(["[UNK]", "[CLS]", "[SEP]", "[MASK]"].map(str::to_owned))
            .zip(0_u32..)
            .collect::<HashMap<_, _>>();
        let mut settings: Value = serde_json::from_str(SETTINGS).expect("settings should parse");
        settings["model"]["vocab"] = serde_json::json!(vocabulary);
        settings["truncation"] = serde_json::json!({"max_length": 128});
        settings["padding"] = serde_json::json!({"strategy": {"Fixed": 128}});
        settings.to_string()
    }

    fn tokenizer_with_max_length(length: usize) -> LocalTokenizer {
        let config = format!(r#"{{"max_length": 128, "model_max_length": {length}}}"#);
        LocalTokenizer::from_json(&small_tokenizer_json(), &config).expect("tokenizer should load")
    }

    fn small_tokenizer() -> LocalTokenizer {
        tokenizer_with_max_length(256)
    }

    // The expected ids and the digest come from the `tokenizers` crate 1.0.1 with this vocabulary.

    #[test]
    fn local_tokenizer_matches_reference_ids() {
        let tokenizer = small_tokenizer();
        let cases: [(&str, &[u32]); 9] = [
            ("", &[101, 102]),
            ("The thing", &[101, 95, 20, 34, 96, 102]),
            ("a[SEP]b [MASK]", &[101, 1, 102, 2, 103, 102]),
            ("[sep]", &[101, 85, 19, 31, 42, 87, 102]),
            ("\u{C9}\u{0}\u{200B}\u{301}A", &[101, 5, 27, 102]),
            ("\u{AC00} x\u{4E2D}y", &[101, 97, 98, 24, 99, 25, 102]),
            (
                "f(a_b)\u{2014}\u{A0}7",
                &[101, 6, 70, 1, 89, 2, 71, 100, 60, 102],
            ),
            ("ab\u{2603}c \u{39F}\u{3A3}", &[101, 100, 100, 102]),
            (&"a".repeat(101), &[101, 100, 102]),
        ];
        for (text, ids) in cases {
            assert_eq!(tokenizer.encode(text), ids, "{text:?}");
        }
        assert_eq!(tokenizer.encode(&"a".repeat(100)).len(), 102);

        let cut = tokenizer.encode(&format!("{}[SEP][SEP]", "the ".repeat(253)));
        assert_eq!((cut.len(), &cut[253..]), (256, &[95, 102, 102][..]));
    }

    /// The model versions of June 2025 and September 2026 state 512 and 256.
    #[test]
    fn local_tokenizer_cuts_texts_where_the_model_version_does() {
        for (stated, length) in [(256, 256), (512, 512), (4096, 512)] {
            let ids = tokenizer_with_max_length(stated).encode(&"the ".repeat(600));
            assert_eq!((ids.len(), ids[length - 1]), (length, END), "{stated}");
        }
    }

    /// Fails when a dependency brings newer Unicode tables that change stored embeddings.
    #[test]
    fn local_tokenizer_classifies_every_character_as_the_reference() {
        let tokenizer = small_tokenizer();
        let mut digest = blake3::Hasher::new();
        for character in ('\0'..='\u{323FF}').chain('\u{E0000}'..='\u{E01FF}') {
            for id in tokenizer.encode(&format!("a{character}b")) {
                digest.update(&id.to_le_bytes());
            }
        }
        assert_eq!(
            digest.finalize().to_hex().as_str(),
            "be407fb35cdac9df849cfd0e5d4fd84434445375dd9afd1326dcac5a6c260f56"
        );
    }

    #[test]
    fn local_tokenizer_refuses_other_settings() {
        let cased = small_tokenizer_json().replace("\"lowercase\":true", "\"lowercase\":false");
        assert!(LocalTokenizer::from_json(&cased, r#"{"model_max_length": 256}"#).is_err());
    }
}
