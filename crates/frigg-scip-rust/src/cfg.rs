//! Evaluates `cfg` conditions for the machine that Frigg runs on.
//!
//! Like a plain `cargo test`, `test` and `debug_assertions` are set, and a flag that nobody sets is
//! false. A build script can set any flag. What depends on such a flag is kept in both cases, so a
//! name that has two declarations then stays open.

use std::collections::{BTreeMap, BTreeSet};
use std::env::consts::{ARCH, FAMILY, OS};

/// Why `cfg` removes something: the flags that have to change to keep it, or none if it is kept.
///
/// Removed code is for a machine or build where these flags are different. All other flags stay as
/// they are, so of several declarations it means the same one as code that is kept, unless one of
/// its own flags chooses between them.
///
/// Every flag is a bit. Two flags can share one, which only leaves more names open. All flags of
/// the target are one, because `windows` excludes `unix`, and a feature that has to be turned on
/// has the bits of those that it turns on too.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct Removal {
    flags: u64,
    features: u64,
}

impl Removal {
    pub(crate) const KEPT: Self = Self {
        flags: 0,
        features: 0,
    };

    /// A feature that is turned on now. What it needs and what needs it can go with it.
    const FEATURE_OFF: Self = Self {
        flags: 0,
        features: 1,
    };

    fn of_flag(name: &str) -> Self {
        let bit = match name {
            "unix" | "windows" => 0,
            _ if name.starts_with("target_") => 0,
            // `docsrs` is set to build documentation.
            _ if name.starts_with("doc") => 1,
            "test" => 2,
            "debug_assertions" => 3,
            "overflow_checks" => 4,
            "panic" => 5,
            "proc_macro" => 6,
            "miri" => 7,
            _ => 8 + number(name) % 56,
        };
        Self {
            flags: 1 << bit,
            features: 0,
        }
    }

    /// A feature that is not turned on, without those that it turns on.
    pub(crate) fn of_feature(package: &str, name: &str) -> Self {
        Self {
            flags: 0,
            features: 1 << (1 + number(package).wrapping_add(number(name)) % 63),
        }
    }

    pub(crate) fn is_kept(self) -> bool {
        self == Self::KEPT
    }

    /// The flags for what both of them remove.
    pub(crate) fn and(self, other: Self) -> Self {
        Self {
            flags: self.flags | other.flags,
            features: self.features | other.features,
        }
    }

    pub(crate) fn shares_flag(self, other: Self) -> bool {
        self.flags & other.flags != 0 || self.features & other.features != 0
    }

    pub(crate) fn bits(self) -> [u64; 2] {
        [self.flags, self.features]
    }
}

fn number(text: &str) -> u64 {
    let bytes = text.bytes().map(u64::from);
    bytes.fold(7, |sum, byte| sum.wrapping_mul(31).wrapping_add(byte))
}

/// What a package decides about conditions.
#[derive(Debug, Default)]
pub(crate) struct Flags {
    pub features: BTreeSet<String>,
    /// The other features of the package, with everything that they turn on.
    pub other_features: BTreeMap<String, Removal>,
    pub has_build_script: bool,
}

/// Whether `condition`, the tokens between the parentheses of `cfg(..)`, holds. Returns nothing if
/// only the build script knows, or if the condition is not understood.
pub(crate) fn holds(condition: &str, flags: &Flags) -> Option<bool> {
    evaluate(condition, flags).0
}

/// Whether and why a condition removes the code after it.
pub(crate) fn removal(condition: &str, flags: &Flags) -> Removal {
    match evaluate(condition, flags) {
        // `any()` depends on nothing.
        (Some(false), Removal::KEPT) => Removal::of_flag("false"),
        (Some(false), reasons) => reasons,
        _ => Removal::KEPT,
    }
}

/// Whether a condition holds, and the flags that make it so.
fn evaluate(condition: &str, flags: &Flags) -> (Option<bool>, Removal) {
    let mut parser = Parser {
        rest: condition,
        flags,
        depth: 0,
    };
    parser.predicate()
}

/// Conditions that are nested deeper are not understood.
const MAX_DEPTH: u8 = 32;

struct Parser<'a> {
    rest: &'a str,
    flags: &'a Flags,
    depth: u8,
}

impl<'a> Parser<'a> {
    fn eat(&mut self, token: char) -> bool {
        self.rest = self.rest.trim_start();
        let rest = self.rest.strip_prefix(token);
        self.rest = rest.unwrap_or(self.rest);
        rest.is_some()
    }

    fn word(&mut self) -> &'a str {
        self.rest = self.rest.trim_start();
        let is_part = |c: char| c.is_alphanumeric() || c == '_' || c == ':';
        let end = self.rest.find(|c| !is_part(c)).unwrap_or(self.rest.len());
        let (word, rest) = self.rest.split_at(end);
        self.rest = rest;
        word
    }

    fn predicate(&mut self) -> (Option<bool>, Removal) {
        const UNKNOWN: (Option<bool>, Removal) = (None, Removal::KEPT);
        let word = self.word();
        if self.eat('(') {
            if self.depth == MAX_DEPTH {
                self.rest = "";
                return UNKNOWN;
            }
            self.depth += 1;
            let mut parts = Vec::new();
            while !self.eat(')') {
                let before = self.rest.len();
                parts.push(self.predicate());
                self.eat(',');
                if self.rest.len() == before {
                    return UNKNOWN;
                }
            }
            self.depth -= 1;
            // One part can decide, and else an unknown one leaves the whole unknown.
            let combined = |decides: bool| {
                let has = |wanted| parts.iter().any(|(holds, _)| *holds == wanted);
                let is_decided = has(Some(decides));
                let holds = (is_decided || !has(None)).then_some(is_decided == decides);
                let reasons = parts.iter().filter(|(part, _)| *part == holds);
                let reasons = reasons.map(|(_, reasons)| *reasons);
                (holds, reasons.fold(Removal::KEPT, Removal::and))
            };
            return match (word, &parts[..]) {
                ("all", _) => combined(false),
                ("any", _) => combined(true),
                ("not", [(holds, reasons)]) => (holds.map(|holds| !holds), *reasons),
                _ => UNKNOWN,
            };
        }
        if self.eat('=') {
            self.eat('"');
            let end = self.rest.find('"').unwrap_or(self.rest.len());
            let value = &self.rest[..end];
            self.rest = self.rest.get(end + 1..).unwrap_or("");
            return (self.is_set(word, value), self.flag(word, value));
        }
        let holds = match word {
            "test" | "debug_assertions" | "true" | "panic" | "overflow_checks" => Some(true),
            "unix" | "windows" => Some(FAMILY == word),
            "false" | "miri" | "doc" | "doctest" | "proc_macro" => Some(false),
            _ => self.unknown(),
        };
        (holds, Removal::of_flag(word))
    }

    fn flag(&self, key: &str, value: &str) -> Removal {
        match key {
            "feature" if self.flags.features.contains(value) => Removal::FEATURE_OFF,
            "feature" => {
                let known = self.flags.other_features.get(value).copied();
                known.unwrap_or_else(|| Removal::of_feature("", value))
            }
            _ => Removal::of_flag(key),
        }
    }

    /// The answer for a flag that has no meaning to Cargo or the language.
    fn unknown(&self) -> Option<bool> {
        (!self.flags.has_build_script).then_some(false)
    }

    fn is_set(&self, key: &str, value: &str) -> Option<bool> {
        Some(match key {
            "feature" => self.flags.features.contains(value),
            "target_os" => OS == value,
            "target_arch" => ARCH == value,
            "target_family" => FAMILY == value,
            "target_vendor" => match OS {
                "macos" | "ios" => value == "apple",
                "windows" => value == "pc",
                _ => value == "unknown",
            },
            "target_env" => match OS {
                "linux" => {
                    value
                        == if cfg!(target_env = "musl") {
                            "musl"
                        } else {
                            "gnu"
                        }
                }
                "windows" => {
                    value
                        == if cfg!(target_env = "gnu") {
                            "gnu"
                        } else {
                            "msvc"
                        }
                }
                _ => value.is_empty(),
            },
            "target_endian" => {
                value
                    == if cfg!(target_endian = "big") {
                        "big"
                    } else {
                        "little"
                    }
            }
            "target_pointer_width" => value == usize::BITS.to_string(),
            "target_has_atomic" => matches!(value, "8" | "16" | "32" | "64" | "ptr"),
            "panic" => value == "unwind",
            // Compiler options and attributes can turn them on.
            "target_feature" => return None,
            _ if key.starts_with("target_") => false,
            _ => return self.unknown(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn conditions_combine() {
        let mut flags = Flags {
            features: BTreeSet::from(["a".to_owned(), "rt".to_owned()]),
            other_features: BTreeMap::new(),
            has_build_script: false,
        };
        for (condition, expected) in [
            ("test", true),
            ("not(test)", false),
            ("feature = \"rt\"", true),
            ("feature = \"net\"", false),
            ("all(feature = \"rt\", not(feature = \"net\"))", true),
            ("any(loom, all(), feature = \"net\",)", true),
            ("any()", false),
            ("all(test, docsrs)", false),
            ("any(unix, windows)", true),
            ("all(unix, windows)", false),
        ] {
            assert_eq!(holds(condition, &flags), Some(expected), "{condition}");
        }
        for condition in [
            "nonsense(((",
            "version(\"1.80\")",
            "target_feature = \"sse2\"",
            &"not(".repeat(100_000),
        ] {
            assert_eq!(holds(condition, &flags), None);
        }

        let removal = |condition| removal(condition, &flags);
        assert!(removal("all(test, feature = \"rt\")").is_kept());
        assert!(!removal("any()").is_kept() && !removal("not(all())").is_kept());
        for (one, other, shares) in [
            ("windows", "target_family = \"wasm\"", true),
            ("feature = \"net\"", "feature = \"net\"", true),
            ("feature = \"net\"", "not(feature = \"rt\")", false),
            ("not(feature = \"a\")", "not(feature = \"rt\")", true),
            ("doc", "any(windows, docsrs)", true),
            ("all(test, loom)", "loom", true),
            ("doc", "all(tokio_unstable, feature = \"rt\", unix)", false),
            (
                "not(feature = \"rt\")",
                "all(feature = \"rt\", loom)",
                false,
            ),
            ("not(any(test, windows))", "windows", false),
            ("all(test, loom)", "not(test)", false),
        ] {
            let found = removal(one).shares_flag(removal(other));
            assert_eq!(found, shares, "{one} and {other}");
        }

        flags.has_build_script = true;
        for (condition, expected) in [
            ("has_i128", None),
            ("not(has_i128)", None),
            ("all(has_i128, windows, unix)", Some(false)),
            ("any(has_i128, test)", Some(true)),
            ("not(any(has_i128, test))", Some(false)),
            ("not(all(has_i128, test))", None),
            ("feature = \"net\"", Some(false)),
            ("miri", Some(false)),
        ] {
            assert_eq!(holds(condition, &flags), expected, "{condition}");
        }
    }
}
