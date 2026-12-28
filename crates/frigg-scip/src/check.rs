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
//! Then give a project to [`moves`], [`broken_code`] and [`broken_states`], and nested code to
//! [`nesting`].
//!
//! Give [`edits`] parts for everything that one file can learn from another. It is the test that
//! finds what the design of this crate cannot rule out, such as an order that changes from run to
//! run.

use std::collections::{BTreeMap, BTreeSet};

use crate::budget::MAX_DEPTH;
use crate::stored::hash_bytes;
use crate::{Document, File, Language, OPEN_PREFIX, Place, Summary, update};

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
    if let Some(earlier) = earlier.filter(|_| summary.is_unchanged) {
        documents.clone_from(&earlier.documents);
    }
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
    assert!(again.summary.is_unchanged, "{:?}", again.summary);
    assert_same(
        &again,
        &run_at(language, texts, None, 1),
        "after a new time",
    );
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

/// What a run says about the names in a project.
#[derive(Default)]
struct Names {
    /// How many places of a name are mentioned.
    mentioned: BTreeMap<String, usize>,
    /// Names with the code that declares what they are linked to.
    links: BTreeSet<(String, String)>,
}

/// The code from a place to the end of its line.
fn code_at<'t>(lines: &BTreeMap<&str, Vec<&'t str>>, path: &str, place: Place) -> &'t str {
    let line: &'t str = lines[path][place.start_line as usize];
    &line[place.start_column as usize..]
}

/// Numbers of local symbols mean something else in every file.
fn unique<'r>(path: &'r str, symbol: &'r str) -> (&'r str, &'r str) {
    match symbol.starts_with("local ") {
        true => (path, symbol),
        false => ("", symbol),
    }
}

impl Names {
    fn of(run: &Run, texts: &Texts) -> Self {
        let lines = texts.iter();
        let lines = lines
            .map(|(path, text)| (path.as_str(), text.split('\n').collect()))
            .collect::<BTreeMap<_, Vec<_>>>();
        let is_empty = |place: Place| {
            (place.start_line, place.start_column) == (place.end_line, place.end_column)
        };
        let mut declared = BTreeMap::new();
        for (path, document) in &run.documents {
            for occurrence in document.occurrences.iter().filter(|one| one.is_definition) {
                let symbol = &document.symbols[occurrence.symbol as usize];
                let code = match is_empty(occurrence.place) {
                    true => path.clone(),
                    false => code_at(&lines, path, occurrence.place)
                        .chars()
                        .take(40)
                        .collect(),
                };
                declared.entry(unique(path, symbol)).or_insert(code);
            }
        }
        let mut names = Self::default();
        for (path, document) in &run.documents {
            let mut last = None;
            for occurrence in &document.occurrences {
                let place = occurrence.place;
                if is_empty(place) {
                    continue;
                }
                let mut name = code_at(&lines, path, place);
                if place.start_line == place.end_line {
                    name = &name[..(place.end_column - place.start_column) as usize];
                }
                if last.replace(place) != Some(place) {
                    *names.mentioned.entry(name.to_owned()).or_default() += 1;
                }
                let symbol = document.symbols[occurrence.symbol as usize].as_str();
                if !occurrence.is_definition && !symbol.starts_with(OPEN_PREFIX) {
                    let target = declared.get(&unique(path, symbol));
                    let target = target.map_or(symbol, String::as_str);
                    names.links.insert((name.to_owned(), target.to_owned()));
                }
            }
        }
        names
    }
}

/// How often a name is written in the files of a project.
fn count(texts: &Texts, name: &str) -> usize {
    let is_part =
        |sign: Option<char>| sign.is_some_and(|sign| sign.is_alphanumeric() || sign == '_');
    let all = texts.values().map(|text| {
        let places = text.match_indices(name).filter(|(at, _)| {
            !is_part(text[..*at].chars().next_back())
                && !is_part(text[at + name.len()..].chars().next())
        });
        places.count()
    });
    all.sum()
}

/// Code that is nested too deep is not known, and must not look like something else.
///
/// `nested` gives a project in which something is nested as often as the number says, such as
/// `f(f(f(x)))` for 3. The number must not change what a name means. Then every name that is linked
/// has to be linked to the same at every depth or be open, and none can be missing.
///
/// Let a name at every level depend on what is inside, as in `((x.y).y).y`. The wrong link is next
/// to the place where a language stops, and further outside nothing shows it.
///
/// Things count as the same if the code looks the same where they are declared, up to the end of
/// the line. So give another line to what a wrong link could lead to.
///
/// Call this for everything that a language follows with [`Budget::deeper`](crate::Budget::deeper):
/// expressions, types, blocks, and declarations inside of others.
pub fn nesting<L: Language>(language: &L, nested: impl Fn(usize) -> Texts) {
    let empty = run(language, &Texts::new(), None);
    let names_at = |depth: usize| {
        let texts = nested(depth);
        let run = run(language, &texts, Some(&empty));
        let names = Names::of(&run, &texts);
        (texts, run.summary, names)
    };
    let (texts, _, few) = names_at(3);
    assert!(!few.links.is_empty(), "no name is linked");
    // Others are also written where they are no names, for example in comments.
    let complete = few.mentioned.iter();
    let complete = complete.filter(|(name, mentioned)| count(&texts, name) == **mentioned);
    let complete = complete.map(|(name, _)| name).collect::<Vec<_>>();
    // A language can go several levels deeper for each that is written, and some around all.
    let limit = MAX_DEPTH as usize;
    let depths = (1..=8).flat_map(|levels| (limit - 12) / levels..=limit / levels + 1);
    for depth in depths.chain([1_000, 10_000]) {
        let (texts, summary, deep) = names_at(depth);
        let wrong = deep.links.difference(&few.links).next();
        assert_eq!(wrong, None, "a wrong link at a depth of {depth}");
        // The summary tells about files that are not complete.
        if summary.unfinished > 0 {
            continue;
        }
        for name in &complete {
            let mentioned = deep.mentioned.get(*name).copied().unwrap_or(0);
            let written = count(&texts, name);
            assert_eq!(mentioned, written, "places of {name} at a depth of {depth}");
        }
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
