//! Runs over a repository, and what one run leaves for the next.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::io;
use std::sync::Mutex;

use rayon::prelude::*;
use rustc_hash::FxHashMap;

use crate::ast::{FileItems, LocalNames};
use crate::cargo;
use crate::lower::read_items;
use crate::project::{FileId, Project, Source};
use crate::resolve::resolve_file;
use crate::stable::{Ids, Mixer, answers, hash_bytes, surroundings};
use crate::store::{Bytes, Declarations, put_bytes, put_number};
use crate::symbols::{Document, document};
use crate::syntax::parse;
use crate::tokens::Origin;
use crate::types::View;
use crate::work::Work;

/// Raise this when the same sources give other results or another state than before.
const VERSION: u64 = 5;

/// How many steps can be done for everything that the files share, and how many every byte of their
/// declarations adds. The projects that this was tried with need two fifths of it at most.
const MIN_SHARED_WORK: usize = 100_000_000;
const SHARED_WORK_PER_BYTE: usize = 20;
const MAX_SHARED_WORK: usize = 1_000_000_000;
/// How many steps can be done for a small file, and how many every byte of it adds. The files that
/// this was tried with need half of it at most.
const MIN_WORK: usize = 20_000_000;
const WORK_PER_BYTE: usize = 200;
/// From twice as many files on, the steps for a small one become fewer, so that all of them together
/// have a limit too.
const MANY_FILES: usize = 1024;

const STANDARD_LIBRARY: &str = include_str!("../std/std.rs");

/// A Rust file or a `Cargo.toml` of the repository.
#[derive(Debug, Clone)]
pub struct File {
    /// Relative to the root of the repository, with `/` between the parts.
    pub path: String,
    /// Changes whenever the text does, for example a hash of the size and time of the file. The
    /// text is read only for a new signature.
    pub signature: u64,
}

/// What a run had to do.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Summary {
    pub files: usize,
    /// Files whose declarations were read from the source.
    pub read: usize,
    /// Files whose names were resolved.
    pub resolved: usize,
}

/// What is known about a file from an earlier run.
#[derive(Debug, Clone, Copy)]
struct Record<'a> {
    signature: u64,
    text: u64,
    facts: &'a [u8],
    places: &'a [u8],
    surroundings: u64,
    /// Positions in the list of answers.
    asked: &'a [u8],
}

struct Earlier<'a> {
    standard_library: (&'a [u8], &'a [u8]),
    /// Questions with the answers that they had, sorted.
    answers: Vec<(u64, u64)>,
    files: FxHashMap<&'a str, Record<'a>>,
}

/// Declarations of a file in this run.
struct Current<'a> {
    text: u64,
    signature: u64,
    declarations: (Cow<'a, [u8]>, Cow<'a, [u8]>),
    is_new: bool,
}

/// What a file leaves for the next run besides its declarations.
struct Resolved {
    asked: Vec<u64>,
    /// False if the file changed after its declarations were read.
    is_current: bool,
}

/// Another number means that the same sources can give other results.
pub fn version() -> u64 {
    let mut mixer = Mixer::new(VERSION);
    mixer.text(env!("CARGO_PKG_VERSION"));
    mixer.text(STANDARD_LIBRARY);
    mixer.finish()
}

fn declarations(text: &str) -> Declarations {
    let items = match parse(text) {
        Some(tree) => read_items(tree.root_node(), text, &Origin::Offset(0)),
        None => FileItems::default(),
    };
    Declarations::of(&items)
}

fn number(bytes: &mut &[u8]) -> Option<u64> {
    let (word, rest) = bytes.split_first_chunk::<8>()?;
    *bytes = rest;
    Some(u64::from_le_bytes(*word))
}

impl<'a> Earlier<'a> {
    /// Reads a state. Returns `None` if it is damaged or from another version.
    fn read(state: &'a [u8]) -> Option<Self> {
        let (state, sum) = state.split_last_chunk::<8>()?;
        if hash_bytes(state) != u64::from_le_bytes(*sum) {
            return None;
        }
        let mut from = Bytes(state);
        if number(&mut from.0)? != version() {
            return None;
        }
        let standard_library = (from.bytes()?, from.bytes()?);
        let count = from.number()?;
        let mut answers = Vec::with_capacity(count.min(state.len() as u64) as usize);
        for _ in 0..count {
            answers.push((number(&mut from.0)?, number(&mut from.0)?));
        }
        let mut files = FxHashMap::default();
        for _ in 0..from.number()? {
            let record = Record {
                signature: number(&mut from.0)?,
                text: number(&mut from.0)?,
                surroundings: number(&mut from.0)?,
                facts: &[],
                places: &[],
                asked: &[],
            };
            files.insert(
                from.text()?,
                Record {
                    facts: from.bytes()?,
                    places: from.bytes()?,
                    asked: from.bytes()?,
                    ..record
                },
            );
        }
        Some(Self {
            standard_library,
            answers,
            files,
        })
    }

    /// The questions that a file asked, by their position.
    fn asked(record: &Record<'_>) -> Option<Vec<usize>> {
        let mut from = Bytes(record.asked);
        let mut positions = Vec::new();
        let mut last = 0;
        while !from.0.is_empty() {
            last += usize::try_from(from.number()?).ok()?;
            positions.push(last);
        }
        Some(positions)
    }
}

/// Hands over results in the order of their numbers.
struct InOrder<T, F> {
    next: usize,
    waiting: BTreeMap<usize, T>,
    take: F,
    result: io::Result<()>,
}

impl<T, F: FnMut(usize, T) -> io::Result<()>> InOrder<T, F> {
    fn add(&mut self, number: usize, value: T) {
        self.waiting.insert(number, value);
        while let Some(value) = self.waiting.remove(&self.next) {
            if self.result.is_ok() {
                self.result = (self.take)(self.next, value);
            }
            self.next += 1;
        }
    }
}

/// Resolves the names of a repository, and only what is necessary after an earlier run.
///
/// `files` are sorted by path and hold every Rust file and manifest. `read` returns the text of a
/// file. `earlier` is the state that the last run returned; if it does not fit, everything is done
/// again.
///
/// `encode` is called on several threads for every Rust file that was resolved. `take` then gets
/// the results in the order of `files`, and `None` for a file about which everything said earlier
/// is still true.
pub fn update<'a, T: Send>(
    files: &[File],
    read: impl Fn(&str) -> Option<String> + Sync,
    earlier: Option<&'a [u8]>,
    encode: impl Fn(Document) -> T + Sync,
    mut take: impl FnMut(&str, Option<T>) -> io::Result<()> + Send,
) -> io::Result<(Vec<u8>, Summary)> {
    let earlier = earlier.and_then(Earlier::read);
    let earlier_file = |path: &str| {
        let earlier = earlier.as_ref()?;
        earlier.files.get(path).copied()
    };

    let paths = files
        .iter()
        .map(|file| file.path.clone())
        .collect::<Vec<_>>();
    let sources = files.par_iter().filter(|file| file.path.ends_with(".rs"));
    let sources = sources.filter_map(|file| {
        let record = earlier_file(&file.path);
        let same = |record: Record<'a>| Current {
            text: record.text,
            signature: file.signature,
            declarations: (Cow::Borrowed(record.facts), Cow::Borrowed(record.places)),
            is_new: false,
        };
        if let Some(record) = record.filter(|record| record.signature == file.signature) {
            return Some((file, same(record)));
        }
        let text = read(&file.path)?;
        let hash = hash_bytes(text.as_bytes());
        if let Some(record) = record.filter(|record| record.text == hash) {
            return Some((file, same(record)));
        }
        let Declarations { facts, places } = declarations(&text);
        let current = Current {
            text: hash,
            signature: file.signature,
            declarations: (Cow::Owned(facts), Cow::Owned(places)),
            is_new: true,
        };
        Some((file, current))
    });
    let sources = sources.collect::<Vec<_>>();

    let standard_library = match &earlier {
        Some(earlier) => {
            let (facts, places) = earlier.standard_library;
            (Cow::Borrowed(facts), Cow::Borrowed(places))
        }
        None => {
            let Declarations { facts, places } = declarations(STANDARD_LIBRARY);
            (Cow::Owned(facts), Cow::Owned(places))
        }
    };
    let facts = sources
        .iter()
        .map(|(_, current)| current.declarations.0.len());
    let shared = MIN_SHARED_WORK + SHARED_WORK_PER_BYTE * facts.sum::<usize>();
    let shared = Work::new(shared.min(MAX_SHARED_WORK));
    let project = Project::new(
        cargo::read_workspace(&paths, &read, &shared),
        (&standard_library.0, &standard_library.1),
        sources.iter().map(|(file, current)| Source {
            path: file.path.clone(),
            facts: &current.declarations.0,
            places: &current.declarations.1,
        }),
        &shared,
    );
    let ids = Ids::new(&project);
    let answers = answers(&project, &ids);

    // A file can need more than one of these allows, so another one can lead to other results.
    let halvings = (sources.len() / MANY_FILES).checked_ilog2().unwrap_or(0);
    let min_work = MIN_WORK.checked_shr(halvings).unwrap_or(0);
    let surroundings = (0..sources.len()).map(|file| {
        let mut mixer = Mixer::new(min_work as u64);
        if let Some(module) = project.module_of_file[file] {
            surroundings(&mut mixer, &project, &ids, module);
        }
        mixer.finish()
    });
    let surroundings = surroundings.collect::<Vec<_>>();
    let answer = |question: u64| answers.get(&question).copied().unwrap_or(0);
    let is_same = earlier.as_ref().map(|earlier| {
        let same = earlier
            .answers
            .iter()
            .map(|(question, old)| answer(*question) == *old);
        same.collect::<Vec<_>>()
    });

    let resolve = |number: usize| -> (Option<T>, Resolved) {
        let (file, current) = &sources[number];
        // The questions of a file whose answers are all the same as before.
        let settled = || {
            let record = earlier_file(&file.path)?;
            if current.is_new || record.surroundings != surroundings[number] {
                return None;
            }
            let (earlier, is_same) = (earlier.as_ref()?, is_same.as_ref()?);
            let questions = Earlier::asked(&record)?.into_iter().map(|position| {
                let is_same = is_same.get(position).copied()?;
                is_same.then(|| earlier.answers[position].0)
            });
            questions.collect::<Option<Vec<_>>>()
        };
        if let Some(asked) = settled() {
            return (
                None,
                Resolved {
                    asked,
                    is_current: true,
                },
            );
        }
        let text = read(&file.path).unwrap_or_default();
        if hash_bytes(text.as_bytes()) != current.text {
            // Places in another text would be wrong. The next run reads the file again.
            let document = Document {
                path: file.path.clone(),
                ..Document::default()
            };
            let resolved = Resolved {
                asked: Vec::new(),
                is_current: false,
            };
            return (Some(encode(document)), resolved);
        }
        let work = match project.is_spent {
            true => 0,
            false => min_work + WORK_PER_BYTE * text.len(),
        };
        let view = View::new(&project, Work::new(work));
        let mut names = LocalNames::new(&project.names);
        let links = resolve_file(&view, &mut names, number as FileId, &text);
        let module = project.module_of_file[number];
        let document = document(&view, &ids, &file.path, &text, module, &links);
        let asked = view.into_asked().into_iter();
        let asked = asked.map(|question| ids.key(question, |name| names.text(name)));
        let mut asked = asked.collect::<Vec<_>>();
        asked.sort_unstable();
        asked.dedup();
        (
            Some(encode(document)),
            Resolved {
                asked,
                is_current: true,
            },
        )
    };

    let mut resolved = Vec::with_capacity(sources.len());
    let mut summary = Summary {
        files: sources.len(),
        read: sources.iter().filter(|(_, current)| current.is_new).count(),
        resolved: 0,
    };
    let collect = Mutex::new(InOrder {
        next: 0,
        waiting: BTreeMap::new(),
        take: |number: usize, (value, state): (Option<T>, Resolved)| {
            summary.resolved += usize::from(value.is_some());
            resolved.push(state);
            take(&sources[number].0.path, value)
        },
        result: Ok(()),
    });
    // The files are started in order, so that few results have to wait for others.
    (0..sources.len()).par_bridge().for_each(|number| {
        let value = resolve(number);
        let mut collect = collect.lock().unwrap_or_else(|error| error.into_inner());
        collect.add(number, value);
    });
    let collect = collect
        .into_inner()
        .unwrap_or_else(|error| error.into_inner());
    collect.result?;

    let mut questions = resolved
        .iter()
        .flat_map(|resolved| &resolved.asked)
        .copied()
        .collect::<Vec<_>>();
    questions.sort_unstable();
    questions.dedup();
    let mut state = Vec::new();
    state.extend(version().to_le_bytes());
    put_bytes(&mut state, &standard_library.0);
    put_bytes(&mut state, &standard_library.1);
    put_number(&mut state, questions.len() as u64);
    for question in &questions {
        state.extend(question.to_le_bytes());
        state.extend(answer(*question).to_le_bytes());
    }
    // The next run treats the others as new files.
    put_number(
        &mut state,
        resolved
            .iter()
            .filter(|resolved| resolved.is_current)
            .count() as u64,
    );
    for (((file, current), resolved), surroundings) in
        sources.iter().zip(&resolved).zip(&surroundings)
    {
        if !resolved.is_current {
            continue;
        }
        state.extend(current.signature.to_le_bytes());
        state.extend(current.text.to_le_bytes());
        state.extend(surroundings.to_le_bytes());
        put_bytes(&mut state, file.path.as_bytes());
        put_bytes(&mut state, &current.declarations.0);
        put_bytes(&mut state, &current.declarations.1);
        let mut asked = Vec::new();
        let mut last = 0;
        let mut position = 0;
        for question in &resolved.asked {
            position += questions[position..].partition_point(|other| other < question);
            put_number(&mut asked, (position - last) as u64);
            last = position;
        }
        put_bytes(&mut state, &asked);
    }
    let sum = hash_bytes(&state);
    state.extend(sum.to_le_bytes());
    Ok((state, summary))
}
