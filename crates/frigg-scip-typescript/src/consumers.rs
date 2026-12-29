//! Files in other languages that can use what TypeScript declares: JavaScript, and components of
//! Vue, Svelte and Astro.
//!
//! Nobody resolves the names in them. But without them a list of all uses would look complete, so
//! every name that the project declares is left open at its first place in such a file. That also
//! counts for comments, texts and generated code: what is left out there could be a use.

use std::borrow::Cow;
use std::ops::Range;

use frigg_scip::{Name, View, Writer};
use rustc_hash::FxHashSet;

use crate::TypeScript;
use crate::config::module_named_in;
use crate::project::{Answer, Question};
use crate::syntax::is_word_part;

const ENDINGS: [&str; 8] = [
    ".js", ".jsx", ".mjs", ".cjs", ".vue", ".svelte", ".astro", ".mdx",
];

/// Symbols cut names that are longer.
const MAX_NAME: usize = 200;

pub(crate) fn is_consumer(path: &str) -> bool {
    ENDINGS.iter().any(|ending| path.ends_with(ending))
}

pub(crate) fn resolve(
    path: &str,
    text: &str,
    view: &View<'_, TypeScript>,
    out: &mut Writer<'_, TypeScript>,
) {
    let mut known = FxHashSet::default();
    let mut waiting = Vec::new();
    each_name(path, text, |at, name| {
        waiting.push(name);
        while let Some(name) = waiting.pop() {
            if !known.insert(Name::of(&name)) {
                continue;
            }
            let is_declared = match view.ask(Question::Known(Name::of(&name))) {
                Some(Answer::Known {
                    is_declared,
                    renamed,
                }) => {
                    waiting.extend(renamed.iter().map(|name| Cow::Borrowed(&**name)));
                    is_declared
                }
                // When nobody answers any more, it could be.
                _ => view.budget().is_spent(),
            };
            if is_declared {
                out.open_as(at.clone(), &name);
            }
        }
    });
}

/// Everything in a file that could be a name of TypeScript, some of it more than once: words, words
/// with a `-` between them, texts in quotes, and modules that these lead to.
fn each_name<'t>(path: &str, text: &'t str, mut each: impl FnMut(Range<usize>, Cow<'t, str>)) {
    let bytes = text.as_bytes();
    let mut at = 0;
    // The words before this place that belong together.
    let mut parts = Vec::<Range<usize>>::new();
    while at < bytes.len() {
        let start = at;
        if matches!(bytes[at], b'"' | b'\'' | b'`') {
            let mut rest = bytes[at + 1..].iter().take(MAX_NAME + 1);
            if let Some(length) = rest.position(|byte| *byte == bytes[at]) {
                let place = at + 1..at + 1 + length;
                let quoted = &text[place.clone()];
                each(place.clone(), quoted.into());
                if let Some(module) = module_named_in(path, quoted) {
                    each(place, module.into());
                }
            }
        }
        while at < bytes.len() && is_word_part(bytes[at]) {
            at += 1;
        }
        if at == start {
            at += 1;
            continue;
        }
        let word = &text[start..at];
        each(start..at, word.into());
        if !word.is_ascii() {
            // These can also be signs, as in `“name”`.
            let is_sign = |sign: char| !sign.is_ascii() && !sign.is_alphanumeric();
            for part in word.split(is_sign).filter(|part| !part.is_empty()) {
                let first = part.as_ptr() as usize - text.as_ptr() as usize;
                each(first..first + part.len(), part.into());
            }
        }
        parts.push(start..at);
        if bytes.get(at) == Some(&b'-') && bytes.get(at + 1).copied().is_some_and(is_word_part) {
            at += 1;
            continue;
        }
        let whole = parts[0].start..at;
        if parts.len() > 1 && whole.len() <= MAX_NAME {
            each(whole.clone(), text[whole.clone()].into());
            if path.ends_with(".vue") {
                // `user-card` can also mean `UserCard` and `userCard`.
                let first = &text[parts[0].clone()];
                let rest = parts[1..].iter().map(|part| capital(&text[part.clone()]));
                let rest = rest.collect::<String>();
                each(whole.clone(), (first.to_owned() + &rest).into());
                each(whole, (capital(first) + &rest).into());
            }
        }
        parts.clear();
    }
}

fn capital(word: &str) -> String {
    let mut signs = word.chars();
    let first = signs.next().into_iter().flat_map(char::to_uppercase);
    first.collect::<String>() + signs.as_str()
}
