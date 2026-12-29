//! Runs over a repository, and what one run leaves for the next.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::io;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock, PoisonError};

use rayon::prelude::*;
use rustc_hash::FxHashMap;

use crate::asked::{Asked, Known, Packed, Part};
use crate::budget::{own_steps, shared_steps};
use crate::stored::{Mixer, hash_bytes, number_bytes};
use crate::view::Ground;
use crate::{
    Budget, Document, In, Language, Out, Role, Source, Stored, Symbols, View, Writer, Written,
};

/// Raise this when the layout of the state or of documents changes.
const VERSION: u64 = 4;

/// Resolving follows the nesting of the code. Only what is used of a stack takes memory.
const STACK_BYTES: usize = 32 << 20;

/// A file of the repository.
#[derive(Debug, Clone)]
pub struct File {
    /// Relative to the root of the repository, with `/` between the parts.
    pub path: String,
    pub bytes: u64,
    /// Changes whenever the text does, for example a hash of the size and time of the file. The
    /// text is read only for a new signature.
    pub signature: u64,
}

/// What a run had to do.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Summary {
    /// Files with a document.
    pub files: usize,
    /// Files whose declarations were read from the source, also without a document.
    pub read: usize,
    /// Files whose names were resolved.
    pub resolved: usize,
    /// Files that were read or resolved, but not completely: the text cannot be read, their
    /// declarations are not known, a budget was spent, or the document became too large. If this
    /// happens with ordinary code, something takes more steps than it should.
    pub unfinished: usize,
    /// Every file has the same text as before, so everything said earlier is still true.
    pub is_unchanged: bool,
}

/// What is known about a file from an earlier run.
#[derive(Debug, Clone, Copy)]
struct Record<'a> {
    signature: u64,
    /// Where the signature is in the state.
    signature_at: usize,
    text: u64,
    facts: Option<&'a [u8]>,
    /// The positions of its questions, or `None` if the file has to be resolved again anyway.
    asked: Option<&'a [u8]>,
    /// How much it took of what the files share.
    shared: u64,
}

struct Earlier<'a, L: Language> {
    /// The state without its hash.
    state: &'a [u8],
    /// Facts of the files that come with the language.
    library: Vec<Option<&'a [u8]>>,
    /// Questions, sorted by their bytes, with the prints and costs of their answers.
    questions: Vec<(L::Question, u64, u64)>,
    /// How many files there were, also without a record because nobody could read them.
    count: u64,
    files: FxHashMap<&'a str, Record<'a>>,
}

/// Facts from this run or an earlier one, or `None` if they are not known.
type Bytes<'a> = Option<Cow<'a, [u8]>>;

/// A file in this run.
struct Current<'a> {
    file: &'a File,
    role: Role,
    /// The hash of the text, or `None` if it cannot be read.
    text: Option<u64>,
    facts: Bytes<'a>,
    /// How much memory the facts take.
    memory: Option<usize>,
    is_new: bool,
}

impl Current<'_> {
    fn has_document(&self) -> bool {
        self.role != Role::Manifest
    }
}

/// What a file leaves for the next run besides its facts.
struct Resolved {
    /// The numbers of its questions, or `None` if a budget was spent. Then the next run tries
    /// again, because nothing says whether it would end the same.
    asked: Option<Vec<u32>>,
    /// How much it took of what the files share.
    shared: u64,
    /// False if the file changed after its facts were read.
    is_current: bool,
    is_unfinished: bool,
}

/// Another number means that the same files can give other results.
pub fn version<L: Language>(language: &L) -> u64 {
    let mut mixer = Mixer::new(VERSION);
    mixer.bytes(L::NAME.as_bytes());
    mixer.number(L::VERSION);
    mixer.bytes(env!("CARGO_PKG_VERSION").as_bytes());
    for (path, text) in language.library() {
        mixer.bytes(path.as_bytes());
        mixer.bytes(text.as_bytes());
    }
    mixer.finish()
}

/// How many bytes the facts of a file can have. Facts repeat only a part of the text.
fn facts_limit(bytes: u64) -> usize {
    usize::try_from(bytes).map_or(usize::MAX, |bytes| bytes.saturating_mul(16) + 512)
}

/// Facts as bytes, or `None` if they are not known or take too much work or memory.
fn declare<L: Language>(language: &L, path: &str, text: &str) -> Option<Vec<u8>> {
    let budget = Budget::for_text(text.len() as u64);
    let facts = language.declare(path, text, &budget)?;
    let mut out = Out::new(facts_limit(text.len() as u64));
    facts.write(&mut out);
    let mut bytes = out.finish().filter(|_| !budget.is_spent())?;
    // They are kept until the state is written.
    bytes.shrink_to_fit();
    Some(bytes)
}

/// Reads the facts of a file with this many bytes and says how much memory they take, or returns
/// `None` if they are damaged or take too much. Real ones need 39 % of the limit at most.
fn read_facts<L: Language>(bytes: &[u8], file: u64) -> Option<(L::Facts, usize)> {
    let limit = facts_limit(file);
    if bytes.len() > limit {
        return None;
    }
    let memory = limit.saturating_mul(4);
    let mut from = In::with_memory(bytes, memory);
    let facts = L::Facts::read(&mut from)?;
    let used = memory - from.memory;
    from.bytes.is_empty().then_some((facts, used))
}

fn put_bytes(out: &mut Vec<u8>, bytes: &[u8]) {
    put_number(out, bytes.len() as u64);
    out.extend_from_slice(bytes);
}

fn put_number(out: &mut Vec<u8>, number: u64) {
    out.extend_from_slice(number_bytes(number, &mut [0; 10]));
}

/// `None` as an empty slice, and others after a byte.
fn put_option(out: &mut Vec<u8>, bytes: Option<&[u8]>) {
    put_number(out, bytes.map_or(0, |bytes| bytes.len() as u64 + 1));
    out.extend_from_slice(bytes.unwrap_or_default());
}

impl<'a, L: Language> Earlier<'a, L> {
    /// Reads a state. Returns `None` if it is damaged or from another version.
    fn read(state: &'a [u8], language: &L) -> Option<Self> {
        let (state, sum) = state.split_last_chunk::<8>()?;
        if hash_bytes(state) != u64::from_le_bytes(*sum) {
            return None;
        }
        let from = &mut In::new(state);
        if from.word()? != version(language) {
            return None;
        }
        let library = (0..from.count()?).map(|_| from.option());
        let library = library.collect::<Option<Vec<_>>>()?;
        let mut questions = Vec::new();
        for _ in 0..from.count()? {
            questions.push((L::Question::read(from)?, from.word()?, from.number()?));
        }
        let count = from.number()?;
        let mut files = FxHashMap::default();
        for _ in 0..from.count()? {
            let path = from.text()?;
            let record = Record {
                signature_at: state.len() - from.bytes.len(),
                signature: from.word()?,
                text: from.word()?,
                facts: from.option()?,
                asked: from.option()?,
                shared: from.number()?,
            };
            files.insert(path, record);
        }
        let is_complete = from.bytes.is_empty() && library.len() == language.library().len();
        is_complete.then_some(Self {
            state,
            library,
            questions,
            count,
            files,
        })
    }
}

impl<'a> In<'a> {
    fn option(&mut self) -> Option<Option<&'a [u8]>> {
        let Some(length) = self.number()?.checked_sub(1) else {
            return Some(None);
        };
        let (taken, rest) = self.bytes.split_at_checked(usize::try_from(length).ok()?)?;
        self.bytes = rest;
        Some(Some(taken))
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
/// `files` are sorted by path. Those without a [`Role`] are left out. `earlier` is the state that the
/// last run returned; if it does not fit, everything is done again.
///
/// `read` returns the text of a file. If it returns `None`, nobody knows what the file declares, and
/// the next run reads it again whatever its signature is.
///
/// `encode` is called on several threads for the document of every file that was resolved. `take` then
/// gets the results in the order of `files`, and `None` for a file about which everything said
/// earlier is still true. When that is so for all files because no text changed, `take` is not called
/// at all, and [`Summary::is_unchanged`] tells.
pub fn update<L: Language, T: Send>(
    language: &L,
    threads: usize,
    files: &[File],
    read: impl Fn(&str) -> Option<String> + Sync,
    earlier: Option<&[u8]>,
    encode: impl Fn(Document) -> T + Sync,
    take: impl FnMut(&str, Option<T>) -> io::Result<()> + Send,
) -> io::Result<(Vec<u8>, Summary)> {
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(threads)
        .stack_size(STACK_BYTES)
        .build()
        .map_err(io::Error::other)?;
    pool.install(|| {
        let earlier = earlier.and_then(|state| Earlier::read(state, language));
        let run = Run {
            language,
            earlier: earlier.as_ref(),
            read: &read,
            encode: &encode,
        };
        run.update(files, take)
    })
}

struct Run<'a, L: Language, R, E> {
    language: &'a L,
    earlier: Option<&'a Earlier<'a, L>>,
    read: &'a R,
    encode: &'a E,
}

impl<'a, L, T, R, E> Run<'a, L, R, E>
where
    L: Language,
    T: Send,
    R: Fn(&str) -> Option<String> + Sync,
    E: Fn(Document) -> T + Sync,
{
    fn record(&self, path: &str) -> Option<Record<'a>> {
        self.earlier?.files.get(path).copied()
    }

    /// Reads what a file declares, from the earlier run if that is still true. A
    /// [`Role::Consumer`] is no source, because it declares nothing.
    fn current(&self, file: &'a File) -> Option<(Current<'a>, Option<Source<L::Facts>>)> {
        let role = self.language.role(&file.path)?;
        let can_declare = role != Role::Consumer;
        let source = |facts| {
            can_declare.then(|| Source {
                path: file.path.clone(),
                facts,
            })
        };
        let same = |record: Record<'a>| {
            let facts = match record.facts {
                Some(_) if !can_declare => return None,
                // Facts that cannot be read are read from the source again.
                Some(bytes) => Some(read_facts::<L>(bytes, file.bytes)?),
                None => None,
            };
            let (facts, memory) = facts.unzip();
            let current = Current {
                file,
                role,
                text: Some(record.text),
                facts: record.facts.map(Cow::Borrowed),
                memory,
                is_new: false,
            };
            Some((current, source(facts)))
        };
        let record = self.record(&file.path);
        if let Some(record) = record.filter(|record| record.signature == file.signature)
            && let Some(same) = same(record)
        {
            return Some(same);
        }
        let Some(text) = (self.read)(&file.path) else {
            // Without the file, others would look as if they were the whole project.
            let current = Current {
                file,
                role,
                text: None,
                facts: None,
                memory: None,
                is_new: true,
            };
            return Some((current, source(None)));
        };
        let hash = hash_bytes(text.as_bytes());
        if let Some(record) = record.filter(|record| record.text == hash)
            && let Some(same) = same(record)
        {
            return Some(same);
        }
        // The next run only has the bytes, so this one uses nothing else.
        let bytes = can_declare.then(|| declare(self.language, &file.path, &text));
        let bytes = bytes.flatten();
        let facts = bytes.as_deref();
        let facts = facts.and_then(|bytes| read_facts::<L>(bytes, text.len() as u64));
        let (facts, memory) = facts.unzip();
        let current = Current {
            file,
            role,
            text: Some(hash),
            facts: bytes.filter(|_| facts.is_some()).map(Cow::Owned),
            memory,
            is_new: true,
        };
        Some((current, source(facts)))
    }

    /// The state after a run in which all files have the same text as before, or `None` if one has
    /// not or was not finished. Only signatures can differ then.
    fn state_of_same_texts(&self, files: &[&File]) -> Option<Vec<u8>> {
        let earlier = self
            .earlier
            .filter(|earlier| earlier.count == files.len() as u64)?;
        let is_same = |file: &&File| {
            let record = self
                .record(&file.path)
                .filter(|record| record.asked.is_some());
            record.is_some_and(|record| {
                record.signature == file.signature
                    || (self.read)(&file.path)
                        .is_some_and(|text| hash_bytes(text.as_bytes()) == record.text)
            })
        };
        if !files.par_iter().all(is_same) {
            return None;
        }
        let mut state = earlier.state.to_vec();
        for file in files {
            let at = self.record(&file.path)?.signature_at;
            state[at..at + 8].copy_from_slice(&file.signature.to_le_bytes());
        }
        let sum = hash_bytes(&state);
        state.extend(sum.to_le_bytes());
        Some(state)
    }

    fn library(&self) -> Vec<(Bytes<'a>, Source<L::Facts>)> {
        let files = self.language.library();
        let files = files.par_iter().enumerate().map(|(number, (path, text))| {
            let read = |bytes: &[u8]| Some(read_facts::<L>(bytes, text.len() as u64)?.0);
            let earlier = self.earlier.and_then(|earlier| {
                let bytes = earlier.library[number]?;
                Some((Some(Cow::Borrowed(bytes)), Some(read(bytes)?)))
            });
            let (bytes, facts) = earlier.unwrap_or_else(|| {
                let bytes = declare(self.language, path, text);
                let facts = bytes.as_deref().and_then(read);
                (bytes.map(Cow::Owned), facts)
            });
            let source = Source {
                path: (*path).to_owned(),
                facts,
            };
            (bytes, source)
        });
        files.collect()
    }

    fn update(
        &self,
        files: &'a [File],
        mut take: impl FnMut(&str, Option<T>) -> io::Result<()> + Send,
    ) -> io::Result<(Vec<u8>, Summary)> {
        let with_role = files
            .iter()
            .filter(|file| self.language.role(&file.path).is_some());
        let with_role = with_role.collect::<Vec<_>>();
        if let Some(state) = self.state_of_same_texts(&with_role) {
            let has_document =
                |file: &&&File| self.language.role(&file.path) != Some(Role::Manifest);
            let summary = Summary {
                files: with_role.iter().filter(has_document).count(),
                is_unchanged: true,
                ..Summary::default()
            };
            return Ok((state, summary));
        }
        let (library, mut sources): (Vec<_>, Vec<_>) = self.library().into_iter().unzip();
        let (files, facts): (Vec<_>, Vec<_>) = files
            .par_iter()
            .filter_map(|file| self.current(file))
            .collect::<Vec<_>>()
            .into_iter()
            .unzip();
        sources.extend(facts.into_iter().flatten());

        // Without another fact there is no other answer.
        let is_same_project = self.earlier.is_some_and(|earlier| {
            earlier.count == files.len() as u64
                && files.iter().all(|current| {
                    let record = self.record(&current.file.path);
                    record.is_some_and(|record| record.facts == current.facts.as_deref())
                })
        });

        let mut symbols = Symbols::new(L::NAME);
        let count = |facts: &Bytes<'_>| facts.as_ref().map_or(0, |facts| facts.len() as u64);
        let own = files.iter().map(|current| count(&current.facts));
        let with_facts = files.iter().filter(|file| file.role != Role::Consumer);
        let text = with_facts.map(|current| current.file.bytes).sum::<u64>();
        // They have less than the text in real projects, but many times as much for small files
        // that are made for it.
        let own = own.sum::<u64>().min(text);
        let budget = Budget::for_text(library.iter().map(count).sum::<u64>() + own);
        // In memory they take up to six times as much as the text in real projects.
        let memory = files
            .iter()
            .filter_map(|current| current.memory)
            .sum::<usize>();
        if memory as u64 > text.saturating_mul(16) + (64 << 20) {
            budget.exhaust();
            for source in &mut sources[library.len()..] {
                source.facts = None;
            }
        }
        let project = self.language.project(sources, &mut symbols, &budget);
        let ground = Ground {
            language: self.language,
            project: &project,
            asked: Asked::new(self.earlier.map_or(0, |earlier| earlier.questions.len())),
        };
        let resolver = Resolver {
            run: self,
            files: &files,
            ground: &ground,
            symbols: &symbols,
            can_link: !budget.is_spent(),
            is_same_project,
            has_shared: AtomicBool::new(true),
            known: self.earlier.map_or_else(Vec::new, |earlier| {
                let known = std::iter::repeat_with(OnceLock::new);
                known.take(earlier.questions.len()).collect()
            }),
        };

        let mut summary = Summary {
            files: files.iter().filter(|file| file.has_document()).count(),
            read: files
                .iter()
                .filter(|current| current.is_new && current.text.is_some())
                .count(),
            ..Summary::default()
        };
        let mut resolved = Vec::with_capacity(files.len());
        let mut shared = shared_steps(files.iter().map(|current| current.file.bytes).sum());
        let collect = Mutex::new(InOrder {
            next: 0,
            waiting: BTreeMap::new(),
            take: |number: usize, (value, state): (Option<T>, Resolved)| {
                let current: &Current<'_> = &files[number];
                // Other threads could have begun with it before the files in front of it had taken
                // everything.
                let has_shared = resolver.has_shared.load(Ordering::Relaxed);
                let (value, state) = match has_shared || state.shared == 0 {
                    true => (value, state),
                    false => resolver.resolve(number),
                };
                match shared.checked_sub(state.shared) {
                    Some(left) => shared = left,
                    None => resolver.has_shared.store(false, Ordering::Relaxed),
                }
                summary.resolved += usize::from(value.is_some());
                let is_unknown = match current.role {
                    Role::Consumer => current.text.is_none(),
                    Role::Source | Role::Manifest => current.is_new && current.facts.is_none(),
                };
                summary.unfinished += usize::from(state.is_unfinished || is_unknown);
                resolved.push(state);
                match current.has_document() {
                    true => take(&current.file.path, value),
                    false => Ok(()),
                }
            },
            result: Ok(()),
        });
        // The files are started in order, so that few results have to wait for others.
        (0..files.len()).par_bridge().for_each(|number| {
            let value = resolver.resolve(number);
            let mut collect = collect.lock().unwrap_or_else(PoisonError::into_inner);
            collect.add(number, value);
        });
        let collect = collect.into_inner();
        collect.unwrap_or_else(PoisonError::into_inner).result?;
        drop(resolver);

        // The state needs memory, too. These are large, and nothing uses them any more.
        let asked = ground.asked;
        rayon::in_place_scope(|scope| {
            scope.spawn(|_| drop(symbols));
            drop(project);
        });
        Ok((self.state(&library, &files, &mut resolved, asked), summary))
    }

    /// Writes down what the next run needs. The result does not depend on the order in which the
    /// threads did something, or on what the earlier run knew.
    fn state(
        &self,
        library: &[Bytes<'_>],
        files: &[Current<'_>],
        resolved: &mut [Resolved],
        asked: Asked,
    ) -> Vec<u8> {
        let asked = asked.into_parts();
        let count = asked.iter().map(|part| part.all().len()).sum();
        let mut positions = vec![u32::MAX; count];
        let used = resolved.iter().filter(|resolved| resolved.is_current);
        let used = used.flat_map(|resolved| resolved.asked.iter().flatten());
        used.for_each(|number| positions[*number as usize] = 0);
        let is_used = |known: Known| positions[known.number as usize] == 0;
        let mut questions = Vec::with_capacity(count);
        let all = asked.iter().flat_map(Part::all);
        questions.extend(all.filter(|(_, known)| is_used(*known)));
        questions.par_sort_unstable_by_key(|(question, _)| *question);

        let mut state = Vec::new();
        state.extend(version(self.language).to_le_bytes());
        put_number(&mut state, library.len() as u64);
        for facts in library {
            put_option(&mut state, facts.as_deref());
        }
        put_number(&mut state, questions.len() as u64);
        for (position, (question, known)) in questions.into_iter().enumerate() {
            positions[known.number as usize] = position as u32;
            state.extend_from_slice(question);
            state.extend(known.print.to_le_bytes());
            put_number(&mut state, known.cost);
        }
        // Only the positions in the sorted table matter from here on. Reuse each file's list.
        resolved.par_iter_mut().for_each(|resolved| {
            if let Some(asked) = &mut resolved.asked {
                for number in &mut *asked {
                    *number = positions[*number as usize];
                }
                asked.sort_unstable();
            }
        });
        put_number(&mut state, files.len() as u64);
        // The next run treats the others as new files.
        let files = files.iter().zip(resolved.iter());
        let files = files.filter(|(_, resolved)| resolved.is_current);
        let files =
            files.filter_map(|(current, resolved)| Some((current, current.text?, resolved)));
        put_number(&mut state, files.clone().count() as u64);
        let mut distances = Vec::new();
        for (current, text, resolved) in files {
            put_bytes(&mut state, current.file.path.as_bytes());
            state.extend(current.file.signature.to_le_bytes());
            state.extend(text.to_le_bytes());
            put_option(&mut state, current.facts.as_deref());
            let asked = resolved.asked.as_ref().map(|asked| {
                distances.clear();
                let mut last = 0;
                for &position in asked {
                    put_number(&mut distances, u64::from(position - last));
                    last = position;
                }
                distances.as_slice()
            });
            put_option(&mut state, asked);
            put_number(&mut state, resolved.shared);
        }
        let sum = hash_bytes(&state);
        state.extend(sum.to_le_bytes());
        state
    }
}

struct Resolver<'a, L: Language, R, E> {
    run: &'a Run<'a, L, R, E>,
    files: &'a [Current<'a>],
    ground: &'a Ground<'a, L>,
    symbols: &'a Symbols,
    can_link: bool,
    is_same_project: bool,
    /// Whether the files in front did not take everything that all of them share.
    has_shared: AtomicBool,
    /// What the answers to the earlier questions are now, as far as somebody looked.
    known: Vec<OnceLock<Known>>,
}

impl<L, T, R, E> Resolver<'_, L, R, E>
where
    L: Language,
    T: Send,
    R: Fn(&str) -> Option<String> + Sync,
    E: Fn(Document) -> T + Sync,
{
    /// The questions of a file, if all answers are the same as before.
    fn settled(&self, current: &Current<'_>) -> Option<Vec<u32>> {
        let earlier = self.run.earlier?;
        let record = self.run.record(&current.file.path)?;
        if current.is_new || !self.can_link {
            return None;
        }
        // Whoever wrote the state must not decide how long this takes.
        let budget = Budget::for_text(current.file.bytes);
        let from = &mut In::new(record.asked?);
        let mut position = 0usize;
        let mut asked = Vec::new();
        while !from.bytes.is_empty() {
            position = position.checked_add(usize::try_from(from.number()?).ok()?)?;
            let (question, print, cost) = earlier.questions.get(position)?;
            let known = &self.known[position];
            let known = match known.get() {
                Some(known) => *known,
                None => {
                    let now = match self.is_same_project {
                        true => self.ground.asked.add(&Packed::new(question), *print, *cost),
                        false => self.ground.print(question, &budget)?,
                    };
                    *known.get_or_init(|| now)
                }
            };
            if known.print != *print {
                return None;
            }
            asked.push(known.number);
        }
        Some(asked)
    }

    fn resolve(&self, number: usize) -> (Option<T>, Resolved) {
        let current = &self.files[number];
        let mut leaves = Resolved {
            asked: Some(Vec::new()),
            shared: 0,
            is_current: true,
            is_unfinished: false,
        };
        if !current.has_document() {
            return (None, leaves);
        }
        let has_shared = self.has_shared.load(Ordering::Relaxed);
        let record = self.run.record(&current.file.path);
        let shared = record.map_or(0, |record| record.shared);
        if (has_shared || shared == 0)
            && let Some(asked) = self.settled(current)
        {
            leaves.asked = Some(asked);
            leaves.shared = shared;
            return (None, leaves);
        }
        let path = &current.file.path;
        let text = (self.run.read)(path).unwrap_or_default();
        let language = self.run.language;
        let can_link = self.can_link;
        let length = text.len() as u64;
        let budget = match has_shared {
            true => Budget::for_text(length),
            false => Budget::for_text_alone(length),
        };
        let all = budget.left();
        let file = (path.as_str(), current.role);
        let mut out = Writer::new(language, self.symbols, &budget, can_link, file, &text);
        if Some(hash_bytes(text.as_bytes())) != current.text {
            // Places in another text would be wrong. The next run reads the file again.
            leaves.is_current = false;
            return (Some((self.run.encode)(out.finish())), leaves);
        }
        let view = View::new(self.ground, &budget);
        language.resolve(path, &text, &view, &mut out);
        let is_certain = can_link && !budget.is_spent();
        leaves.is_unfinished = !is_certain || out.is_full();
        leaves.asked = is_certain.then(|| view.into_asked());
        if has_shared {
            leaves.shared = (all - budget.left()).saturating_sub(own_steps(length));
        }
        (Some((self.run.encode)(out.finish())), leaves)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::view::tests::Greedy;

    /// Facts that were not made from the text are read from it again, if that shows.
    #[test]
    fn impossible_facts_in_a_state_are_not_used() {
        let text = "1";
        let read_with = |facts: Option<&[u8]>| {
            let mut state = version(&Greedy).to_le_bytes().to_vec();
            // No library, no questions, and one file with a record.
            state.extend([0, 0, 1, 1]);
            put_bytes(&mut state, b"a");
            state.extend(5u64.to_le_bytes());
            state.extend(hash_bytes(text.as_bytes()).to_le_bytes());
            put_option(&mut state, facts);
            put_option(&mut state, None);
            put_number(&mut state, 0);
            let sum = hash_bytes(&state);
            state.extend(sum.to_le_bytes());
            let file = File {
                path: "a".to_owned(),
                bytes: text.len() as u64,
                signature: 5,
            };
            let read = |_: &str| Some(text.to_owned());
            let updated = update(&Greedy, 1, &[file], read, Some(&state), drop, |_, _| Ok(()));
            updated.map(|(_, summary)| summary.read).ok()
        };
        let copies = |count: usize| {
            let mut out = Out::new(usize::MAX);
            vec![Box::<str>::from(text); count].write(&mut out);
            out.bytes
        };
        assert_eq!(read_with(Some(&copies(1))), Some(0));
        assert_eq!(read_with(None), Some(0));
        assert_eq!(read_with(Some(&copies(10_000))), Some(1));
        // Empty ones are one byte each, but take sixteen bytes of memory.
        let empty = |count: u16| {
            let mut out = Out::new(usize::MAX);
            vec![Box::<str>::from(""); count.into()].write(&mut out);
            out.bytes
        };
        assert_eq!(read_with(Some(&empty(100))), Some(0));
        assert_eq!(read_with(Some(&empty(200))), Some(1));
        assert_eq!(read_with(Some(&copies(1)[1..])), Some(1));
        assert_eq!(read_with(Some(&[copies(1), vec![0]].concat())), Some(1));
    }
}
