//! Scans JavaScript, Vue, Svelte, Astro and Angular templates for possible TypeScript uses.
//!
//! Each matching project name stays open at its first occurrence, even in comments, strings
//! or generated code. This flags incomplete references without claiming a resolved target.
//! See the crate documentation for missed cases.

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

/// Match the symbol writer's name length limit.
const MAX_NAME: usize = 200;
/// Charge each expansion separately because one export alias can represent many names.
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
        // Scan HTML only when a `templateUrl` matches its path or basename.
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

/// Mark the first occurrence of each possible project name open, including export aliases.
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
                // Budget exhaustion cannot rule out a project declaration.
                _ => view.budget().is_spent(),
            };
            if is_declared {
                out.open_as(at.clone(), &name);
            }
        }
    });
}

/// Enumerate words, hyphenated names, quoted text and possible module keys. Duplicates
/// are removed by the caller.
fn each_name<'t>(
    path: &str,
    text: &'t str,
    part: Range<usize>,
    is_vue: bool,
    mut each: impl FnMut(Range<usize>, Cow<'t, str>),
) {
    let bytes = &text.as_bytes()[..part.end];
    let mut at = part.start;
    // Accumulate hyphen-separated words as one candidate.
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
            // Unicode punctuation can also delimit words, as in `“name”`.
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

/// Expand Vue tags, event handlers and directives to candidate TypeScript spellings.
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
