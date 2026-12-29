//! Files in other languages that can use what TypeScript declares: JavaScript, components of Vue,
//! Svelte and Astro, and templates of Angular.
//!
//! Nobody resolves the names in them. But without them a list of all uses would look complete, so
//! every name that the project declares is left open at its first place in such a file. That also
//! counts for comments, texts and generated code: what is left out there could be a use.
//! The start of the crate says which uses are not found.

use std::borrow::Cow;
use std::ops::Range;

use frigg_scip::{Name, View, Writer};
use rustc_hash::FxHashSet;

use crate::TypeScript;
use crate::config::{module_ending, module_named_in};
use crate::project::{Answer, Question};
use crate::syntax::is_word_part;

const ENDINGS: [&str; 9] = [
    ".js", ".jsx", ".mjs", ".cjs", ".vue", ".svelte", ".astro", ".mdx", TEMPLATE,
];
const TEMPLATE: &str = ".html";

/// Symbols cut names that are longer.
const MAX_NAME: usize = 200;
/// How many steps it takes to leave another name for the same thing open. A few letters can stand
/// for any number of them.
const COST_OF_NAME: usize = 100;

pub(crate) fn is_consumer(path: &str) -> bool {
    ENDINGS.iter().any(|ending| path.ends_with(ending))
}

pub(crate) fn resolve(
    path: &str,
    text: &str,
    view: &View<'_, TypeScript>,
    out: &mut Writer<'_, TypeScript>,
) {
    if path.ends_with(TEMPLATE) {
        // Most of these have nothing to do with the project.
        let name = path.rsplit('/').next().unwrap_or(path);
        let mut names = [Name::of(&format!("/{path}")), Name::of(name)].into_iter();
        if !names.any(|name| view.ask(Question::Template(name)).is_some()) {
            return;
        }
    }
    let is_vue = path.ends_with(".vue");
    let mut known = FxHashSet::default();
    open_names(path, text, 0..text.len(), is_vue, &mut known, view, out);
}

/// Leaves everything open in a part of a file that could be a name of the project and is not known
/// yet.
pub(crate) fn open_names(
    path: &str,
    text: &str,
    part: Range<usize>,
    is_vue: bool,
    known: &mut FxHashSet<Name>,
    view: &View<'_, TypeScript>,
    out: &mut Writer<'_, TypeScript>,
) {
    let mut waiting = Vec::new();
    each_name(path, text, part, is_vue, |at, name| {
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
                    let cost = renamed.len().saturating_mul(COST_OF_NAME);
                    if view.budget().spend(cost) {
                        waiting.extend(renamed.iter().map(|name| Cow::Borrowed(&**name)));
                    }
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

/// Everything in a part of a file that could be a name of TypeScript, some of it more than once:
/// words, words with a `-` between them, texts in quotes, and modules that these lead to.
fn each_name<'t>(
    path: &str,
    text: &'t str,
    part: Range<usize>,
    is_vue: bool,
    mut each: impl FnMut(Range<usize>, Cow<'t, str>),
) {
    let bytes = &text.as_bytes()[..part.end];
    let mut at = part.start;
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
                let module = module_named_in(path, quoted).or_else(|| {
                    let before = text[part.start..at].trim_end();
                    let mut words = ["from", "import", "import(", "require("].iter();
                    let is_module = quoted.contains('/')
                        || quoted.starts_with(['#', '~', '@', '$'])
                        || words.any(|word| before.ends_with(word));
                    module_ending(quoted).filter(|_| is_module)
                });
                if let Some(module) = module {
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
        if whole.len() <= MAX_NAME {
            if parts.len() > 1 {
                each(whole.clone(), text[whole.clone()].into());
            }
            if is_vue {
                let words = parts.iter().map(|part| &text[part.clone()]);
                let words = words.collect::<Vec<_>>();
                let before = &text[part.start..whole.start];
                for name in names_in_vue(&words, before) {
                    each(whole.clone(), name.into());
                }
            }
        }
        parts.clear();
    }
}

/// What a name in a template of Vue can also mean, by its words and the text before it.
fn names_in_vue(words: &[&str], before: &str) -> Vec<String> {
    let capitals = |words: &[&str]| words.iter().map(|word| capital(word)).collect::<String>();
    let mut names = Vec::new();
    // `user-card` can be `UserCard` and `userCard`, and `<card>` can be `Card`.
    if words.len() > 1 {
        names.push(words[0].to_owned() + &capitals(&words[1..]));
    }
    if words.len() > 1 || before.ends_with('<') || before.ends_with("</") {
        names.push(capitals(words));
    }
    // `@save-item` calls `onSaveItem`.
    if before.ends_with('@') || before.ends_with("v-on:") {
        names.push("on".to_owned() + &capitals(words));
    }
    // `v-focus-trap` is the directive `focusTrap`, or `vFocusTrap`.
    if let ["v", first, rest @ ..] = words {
        names.push((*first).to_owned() + &capitals(rest));
    }
    names
}

fn capital(word: &str) -> String {
    let mut signs = word.chars();
    let first = signs.next().into_iter().flat_map(char::to_uppercase);
    first.collect::<String>() + signs.as_str()
}
