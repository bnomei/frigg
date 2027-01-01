//! Shared resolver checks for incremental equivalence, incomplete input and depth limits.
//!
//! ```ignore
//! // Each edit replaces or removes one part.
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
//! Vary each cross-file dependency in [`edits`] to expose missing invalidations and
//! order-dependent results.

use std::collections::{BTreeMap, BTreeSet};

use crate::budget::MAX_DEPTH;
use crate::stored::hash_bytes;
use crate::{Document, File, Language, OPEN_PREFIX, OUTSIDE_PREFIX, Place, Summary, update};

/// In-memory project in repository path order.
pub type Texts = BTreeMap<String, String>;

/// Complete test snapshot, including documents reused from the previous run.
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

/// Indexes in-memory sources from scratch or from a previous snapshot.
pub fn run<L: Language>(language: &L, texts: &Texts, earlier: Option<&Run>) -> Run {
    run_at(language, texts, earlier, 0, None)
}

/// Vary signatures independently of text. Unreadable paths remain in the file list.
fn run_at<L: Language>(
    language: &L,
    texts: &Texts,
    earlier: Option<&Run>,
    time: u64,
    unreadable: Option<&str>,
) -> Run {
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
        |path| {
            texts
                .get(path)
                .filter(|_| unreadable != Some(path))
                .cloned()
        },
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

/// Checks incremental documents and state against fresh runs and requires some reuse.
///
/// Supply at least one part. Each path has ordered parts, each omitted or selected
/// from a nonempty list of variants. Omitting all parts removes the file; an empty
/// string keeps it present. `EDITS_PROJECTS` overrides the number of generated projects.
pub fn edits<L: Language>(language: &L, files: &[(&str, &[&[&str]])], projects: u64) {
    let from_outside = std::env::var("EDITS_PROJECTS").ok();
    let from_outside = from_outside.and_then(|count| count.parse().ok());
    // Reuse only bundled declarations for the fresh baseline.
    let empty = run(language, &Texts::new(), None);
    let parts = files.iter();
    let parts = parts.flat_map(|(path, parts)| parts.iter().map(move |part| (*path, *part)));
    let parts = parts.collect::<Vec<_>>();
    let mut kept = 0;
    for seed in 0..from_outside.unwrap_or(projects) {
        let mut random = Random(seed);
        // One past the last variant means omission.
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

/// Checks that a leading newline invalidates only its file and changed timestamps
/// alone invalidate nothing.
pub fn moves<L: Language>(language: &L, texts: &Texts) {
    let first = run(language, texts, None);
    let again = run_at(language, texts, Some(&first), 1, None);
    assert!(again.summary.is_unchanged, "{:?}", again.summary);
    assert_same(
        &again,
        &run_at(language, texts, None, 1, None),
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

/// Checks that losing access to a listed file can open references but cannot
/// redirect them or introduce outside targets. Uses of remaining project names
/// must stay visible. Recovery and deletion must match fresh runs.
///
/// Document the reason for each excluded path in `except` at the call site.
pub fn unreadable_files<L: Language>(language: &L, texts: &Texts, except: &[&str]) {
    let empty = run(language, &Texts::new(), None);
    let complete = run(language, texts, Some(&empty));
    let counts = |path: &&String| language.role(path).is_some() && !except.contains(&path.as_str());
    let mut wrong = Vec::new();
    for path in texts.keys().filter(counts) {
        let without = run_at(language, texts, Some(&empty), 0, Some(path));
        assert!(without.summary.unfinished > 0, "without {path}");
        let found = wrong_without(texts, &complete, &without, path).into_iter();
        wrong.extend(found.map(|name| format!("without {path}: {name}")));
        let again = run(language, texts, Some(&without));
        assert_same(&again, &complete, &format!("after {path} could be read"));
        let mut others = texts.clone();
        others.remove(path);
        // Exercise deletion alone and alongside an edit to another document.
        for edited in [None, without.documents.keys().rfind(|other| *other != path)] {
            if let Some(text) = edited.and_then(|other| others.get_mut(other)) {
                text.insert(0, '\n');
            }
            let again = run(language, &others, Some(&without));
            let fresh = run(language, &others, Some(&empty));
            let what = format!("after {path} was deleted and {edited:?} edited");
            assert_same(&again, &fresh, &what);
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

fn wrong_without(texts: &Texts, complete: &Run, without: &Run, unreadable: &str) -> Vec<String> {
    let lines = lines_of(texts);
    let [known, less] = [complete, without].map(|run| {
        let mut declared = BTreeMap::<_, BTreeSet<_>>::new();
        for (path, document) in run.documents.iter().filter(|(path, _)| *path != unreadable) {
            for occurrence in document.occurrences.iter().filter(|one| one.is_definition) {
                let symbol = unique(path, &document.symbols[occurrence.symbol as usize]);
                let places = declared.entry(symbol).or_default();
                places.insert((path.as_str(), occurrence.place));
            }
        }
        declared
    });
    let mut names = BTreeSet::new();
    for (path, document) in &without.documents {
        // Local definitions cannot satisfy cross-file references.
        let is_local = |symbol: u32| document.symbols[symbol as usize].starts_with("local ");
        let defined = document.occurrences.iter();
        let defined = defined.filter(|one| one.is_definition && !is_local(one.symbol));
        names.extend(defined.map(|one| name_at(&lines, path, one.place)));
    }
    let is_affected = |path, symbol: &String| {
        !symbol.starts_with(OPEN_PREFIX)
            && !symbol.starts_with(OUTSIDE_PREFIX)
            && !known.contains_key(&unique(path, symbol))
    };
    let links = |document: &Document| {
        let mut links = BTreeMap::<_, BTreeSet<_>>::new();
        for occurrence in document.occurrences.iter().filter(|one| !one.is_definition) {
            let symbol = document.symbols[occurrence.symbol as usize].clone();
            links.entry(occurrence.place).or_default().insert(symbol);
        }
        links
    };
    let mut wrong = Vec::new();
    for (path, document) in complete
        .documents
        .iter()
        .filter(|(path, _)| *path != unreadable)
    {
        let Some(found) = without.documents.get(path) else {
            wrong.push(format!("{path} has no document"));
            continue;
        };
        let mentioned = found.occurrences.iter().map(|one| one.place);
        let mentioned = mentioned.collect::<BTreeSet<_>>();
        let (expected, found) = (links(document), links(found));
        for (place, symbols) in &expected {
            // String paths cannot be represented as open identifiers.
            let name = name_at(&lines, path, *place);
            let is_link = symbols
                .iter()
                .any(|symbol| !symbol.starts_with(OUTSIDE_PREFIX));
            if is_link && is_name(name) && names.contains(name) && !mentioned.contains(place) {
                let is_affected = symbols.iter().any(|symbol| is_affected(path, symbol));
                wrong.push(format!(
                    "{path} {place:?} {name} is missing: {symbols:?}, affected: {is_affected}"
                ));
            }
        }
        for (place, symbols) in &found {
            let expected = expected.get(place).into_iter().flatten();
            let expected = expected.collect::<Vec<_>>();
            for symbol in symbols {
                let places = less.get(&unique(path, symbol));
                // Symbol spelling can change while definition sites remain stable.
                let is_same = |other: &&String| {
                    *other == symbol
                        || places.is_some() && known.get(&unique(path, other)) == places
                };
                if !symbol.starts_with(OPEN_PREFIX) && !expected.iter().any(is_same) {
                    let is_affected = expected.iter().any(|symbol| is_affected(path, symbol));
                    let name = name_at(&lines, path, *place);
                    wrong.push(format!(
                        "{path} {place:?} {name} is {symbol}, not {expected:?}, affected: {is_affected}"
                    ));
                }
            }
        }
    }
    wrong
}

/// Compares incremental and fresh runs on `count` independently damaged copies of
/// a nonempty project. Each seed mutates one file, starting from the intact text.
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

/// Reference coverage and targets for comparison across nesting depths.
#[derive(Default)]
struct Names {
    /// Occurrence counts by spelling.
    mentioned: BTreeMap<String, usize>,
    /// Targets identified by declaration text rather than shifting offsets.
    links: BTreeSet<(String, String)>,
}

fn lines_of(texts: &Texts) -> BTreeMap<&str, Vec<&str>> {
    let lines = texts.iter();
    let lines = lines.map(|(path, text)| (path.as_str(), text.split('\n').collect()));
    lines.collect()
}

fn is_name(code: &str) -> bool {
    !code.is_empty()
        && code
            .chars()
            .all(|sign| sign.is_alphanumeric() || sign == '_')
}

/// The code from a place to the end of its line.
fn code_at<'t>(lines: &BTreeMap<&str, Vec<&'t str>>, path: &str, place: Place) -> &'t str {
    let line: &'t str = lines[path][place.start_line as usize];
    &line[place.start_column as usize..]
}

/// The code at a place, or its first line.
fn name_at<'t>(lines: &BTreeMap<&str, Vec<&'t str>>, path: &str, place: Place) -> &'t str {
    let code = code_at(lines, path, place);
    match place.start_line == place.end_line {
        true => &code[..(place.end_column - place.start_column) as usize],
        false => code,
    }
}

/// Local symbol numbers are unique only within a file.
fn unique<'r>(path: &'r str, symbol: &'r str) -> (&'r str, &'r str) {
    match symbol.starts_with("local ") {
        true => (path, symbol),
        false => ("", symbol),
    }
}

impl Names {
    fn of(run: &Run, texts: &Texts) -> Self {
        let lines = lines_of(texts);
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
                let name = name_at(&lines, path, place);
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

/// Checks that depth cutoffs open references rather than redirecting or hiding them.
///
/// `nested(depth)` must preserve name meanings. Make each level depend on the inner
/// result, as in `((x.y).y).y`, to expose errors near the [`crate::Budget::deeper`] limit.
/// At depth three, include at least one non-open reference. Give competing declarations
/// distinct text within the first 40 characters from the name on the same line.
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
    // Exclude spellings also found in comments or other non-name contexts.
    let complete = few.mentioned.iter();
    let complete = complete.filter(|(name, mentioned)| count(&texts, name) == **mentioned);
    let complete = complete.map(|(name, _)| name).collect::<Vec<_>>();
    // One syntax level can require several recursive calls.
    let limit = MAX_DEPTH as usize;
    let depths = (1..=8).flat_map(|levels| (limit - 12) / levels..=limit / levels + 1);
    for depth in depths.chain([1_000, 10_000]) {
        let (texts, summary, deep) = names_at(depth);
        let wrong = deep.links.difference(&few.links).next();
        assert_eq!(wrong, None, "a wrong link at a depth of {depth}");
        // Incomplete documents may omit occurrences but must not introduce wrong links.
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

/// Checks version rejection and `count` cases each of corruption and resealed mutations.
/// Corrupt state must rebuild cleanly; resealed state must not prevent completion.
pub fn broken_states<L: Language>(language: &L, texts: &Texts, count: u64) {
    let fresh = run(language, texts, None);
    // Force resolution past the unchanged-text fast path.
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
            // Keep the version to exercise decoding past the header.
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
        // Checksums do not authenticate cached facts for unchanged files.
        run(language, &edited, Some(&forged));
    }
}
