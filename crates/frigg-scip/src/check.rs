//! Tests that every language needs.
//!
//! ```ignore
//! // Every part of a file has some variants, and an edit exchanges or removes one.
//! check::edits(&Go, &[
//!     ("go.mod", &[&["module example.com/app\n"]]),
//!     ("a.go", &[
//!         &["package app\n"],
//!         &["type A struct { b B }\n", "type A struct { b *C }\n", "type A = B\n"],
//!     ]),
//!     ("b.go", &[
//!         &["package app\n", "package other\n"],
//!         &["func f(a A) { a.b.run() }\n"],
//!     ]),
//! ], 50);
//! ```
//!
//! Then give a project to [`moves`], [`broken_code`] and [`broken_states`].
//!
//! Give [`edits`] parts for everything that one file can learn from another. It is the test that
//! finds what the design of this crate cannot rule out, such as an order that changes from run to
//! run.

use std::collections::BTreeMap;

use crate::stored::hash_bytes;
use crate::{Document, File, Language, Summary, update};

/// The texts of a project by their paths.
pub type Texts = BTreeMap<String, String>;

/// A run and everything that it said.
#[derive(Debug, Clone, Default)]
pub struct Run {
    pub documents: BTreeMap<String, Document>,
    pub state: Vec<u8>,
    pub summary: Summary,
}

struct Random(u64);

impl Random {
    fn below(&mut self, limit: usize) -> usize {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mixed = (self.0 ^ (self.0 >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        let mixed = (mixed ^ (mixed >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        ((mixed ^ (mixed >> 31)) % limit.max(1) as u64) as usize
    }
}

/// Resolves the names of a project, and continues from an earlier run if there is one.
pub fn run<L: Language>(language: &L, texts: &Texts, earlier: Option<&Run>) -> Run {
    run_at(language, texts, earlier, 0)
}

/// Another `time` makes all files look as if they were written again.
fn run_at<L: Language>(language: &L, texts: &Texts, earlier: Option<&Run>, time: u64) -> Run {
    let files = texts.iter().map(|(path, text)| File {
        path: path.clone(),
        bytes: text.len() as u64,
        signature: hash_bytes(text.as_bytes()) ^ time,
    });
    let mut documents = BTreeMap::new();
    let updated = update(
        language,
        4,
        &files.collect::<Vec<_>>(),
        |path| texts.get(path).cloned(),
        earlier.map(|earlier| earlier.state.as_slice()),
        |document| document,
        |path, document| {
            let kept = || earlier?.documents.get(path).cloned();
            let document = document.or_else(kept);
            documents.extend(document.map(|document| (path.to_owned(), document)));
            Ok(())
        },
    );
    let (state, summary) = updated.expect("nothing here can fail");
    Run {
        documents,
        state,
        summary,
    }
}

#[track_caller]
fn assert_same(next: &Run, fresh: &Run, what: &str) {
    for (path, document) in &fresh.documents {
        let next = next.documents.get(path);
        let (next, document) = (next.map(ToString::to_string), document.to_string());
        assert_eq!(next, Some(document), "{path}, {what}");
    }
    assert!(next.documents == fresh.documents, "{what}");
    assert!(next.state == fresh.state, "the state, {what}");
}

/// Continuing after an edit has to say the same as starting again.
///
/// `files` are paths with the parts of the file. Of every part the file has one of the variants,
/// or none. `projects` is how many are put together from them; the variable `EDITS_PROJECTS` sets
/// another number.
pub fn edits<L: Language>(language: &L, files: &[(&str, &[&[&str]])], projects: u64) {
    let from_outside = std::env::var("EDITS_PROJECTS").ok();
    let from_outside = from_outside.and_then(|count| count.parse().ok());
    // Reading the library takes long for some languages.
    let empty = run(language, &Texts::new(), None);
    let parts = files.iter();
    let parts = parts.flat_map(|(path, parts)| parts.iter().map(move |part| (*path, *part)));
    let parts = parts.collect::<Vec<_>>();
    let mut kept = 0;
    for seed in 0..from_outside.unwrap_or(projects) {
        let mut random = Random(seed);
        // Every part has one more choice, which is to be left out.
        let choices = parts.iter().map(|(_, variants)| match random.below(8) {
            0 => variants.len(),
            _ => random.below(variants.len()),
        });
        let mut choices = choices.collect::<Vec<_>>();
        let mut last = empty.clone();
        for step in 0..13 {
            let mut edited = "nothing";
            if step > 0 {
                let number = random.below(parts.len());
                let (path, variants) = parts[number];
                let other = choices[number] + 1 + random.below(variants.len());
                choices[number] = other % (variants.len() + 1);
                edited = variants.get(choices[number]).copied().unwrap_or(path);
            }
            let mut texts = Texts::new();
            for ((path, variants), choice) in parts.iter().zip(&choices) {
                if let Some(variant) = variants.get(*choice) {
                    texts
                        .entry((*path).to_owned())
                        .or_default()
                        .push_str(variant);
                }
            }
            let next = run(language, &texts, Some(&last));
            let fresh = run(language, &texts, Some(&empty));
            let what = format!("step {step} of project {seed}, after an edit of {edited}");
            assert_same(&next, &fresh, &what);
            kept += next.summary.files - next.summary.resolved;
            last = next;
        }
    }
    assert!(kept > 0, "every edit resolved every file again");
}

/// An empty line at the start of a file leads to no work in other files, and the same texts with
/// other times lead to none at all.
pub fn moves<L: Language>(language: &L, texts: &Texts) {
    let first = run(language, texts, None);
    let again = run_at(language, texts, Some(&first), 1);
    assert_eq!((again.summary.read, again.summary.resolved), (0, 0));
    for path in first.documents.keys() {
        let mut texts = texts.clone();
        if let Some(text) = texts.get_mut(path) {
            text.insert(0, '\n');
        }
        let next = run(language, &texts, Some(&first));
        assert_same(&next, &run(language, &texts, None), path);
        let Summary { read, resolved, .. } = next.summary;
        assert_eq!((read, resolved), (1, 1), "after moving what is in {path}");
    }
}

/// Broken code ends no run, and continuing after it says the same as starting again. `count` is
/// how often a file is broken.
pub fn broken_code<L: Language>(language: &L, texts: &Texts, count: u64) {
    let empty = run(language, &Texts::new(), None);
    let intact = run(language, texts, Some(&empty));
    let paths = texts.keys().collect::<Vec<_>>();
    for seed in 0..count {
        let mut random = Random(seed);
        let path = paths[random.below(paths.len())];
        let mut texts = texts.clone();
        let Some(text) = texts.get_mut(path) else {
            continue;
        };
        for _ in 0..=random.below(3) {
            let mut place = || text.floor_char_boundary(random.below(text.len() + 1));
            let (one, other, to) = (place(), place(), place());
            let part = one.min(other)..one.max(other);
            match random.below(3) {
                0 => text.truncate(one),
                1 => text.replace_range(part, ""),
                _ => {
                    let part = text[part].to_owned();
                    text.insert_str(to, &part);
                }
            }
        }
        let next = run(language, &texts, Some(&intact));
        let fresh = run(language, &texts, Some(&empty));
        assert_same(
            &next,
            &fresh,
            &format!("{path} was broken with seed {seed}"),
        );
    }
}

/// A damaged state is not used, and one that somebody forged ends no run and does not make it
/// long. `count` is how many are tried of each.
pub fn broken_states<L: Language>(language: &L, texts: &Texts, count: u64) {
    let fresh = run(language, texts, None);
    // Something to do that uses the rest of the state.
    let mut edited = texts.clone();
    if let Some(text) = fresh
        .documents
        .keys()
        .next_back()
        .and_then(|path| edited.get_mut(path))
    {
        text.insert(0, '\n');
    }
    let intact = fresh.state.len() - 8;
    let seal = |state: &mut Vec<u8>| {
        let sum = hash_bytes(state);
        state.extend(sum.to_le_bytes());
    };
    let mut other = fresh.clone();
    other.state.truncate(intact);
    // The state starts with the version.
    other.state[0] ^= 1;
    seal(&mut other.state);
    let next = run(language, texts, Some(&other));
    assert_same(&next, &fresh, "after another version");
    assert_eq!(next.summary, fresh.summary, "after another version");
    for seed in 0..count {
        let mut random = Random(seed);
        let mut damaged = fresh.clone();
        match random.below(2) {
            0 => damaged.state.truncate(random.below(fresh.state.len())),
            _ => damaged.state[random.below(fresh.state.len())] ^= 1 << random.below(8),
        }
        let next = run(language, texts, Some(&damaged));
        assert_same(&next, &fresh, &format!("damaged with seed {seed}"));

        let mut forged = fresh.clone();
        forged.state.truncate(intact);
        for _ in 0..=random.below(4) {
            // The version at the start stays, because without it nothing else is read.
            let at = 8 + random.below(forged.state.len() - 8);
            let end = (at + 1 + random.below(12)).min(forged.state.len());
            match random.below(4) {
                0 => forged.state[at] = random.below(256) as u8,
                1 => forged.state[at] = random.below(8) as u8,
                2 => drop(forged.state.drain(at..end)),
                _ => {
                    let part = forged.state[at..end].to_vec();
                    let to = 8 + random.below(forged.state.len() - 7);
                    forged.state.splice(to..to, part);
                }
            }
        }
        seal(&mut forged.state);
        // What it says about files that did not change cannot be checked. It only has to end.
        run(language, &edited, Some(&forged));
    }
}
