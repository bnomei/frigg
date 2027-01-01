//! Blood's two-pass indexer persists declarations and lookup fingerprints separately.
//! A dependency change can require new references without reparsing declarations.

use std::borrow::Cow;
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::io;
use std::iter::repeat;
use std::path::Path;
use std::sync::Arc;

use frigg_scip::{File, Guess, OPEN_PREFIX, OUTSIDE_PREFIX, Role, SYMBOL_PREFIX, Summary};
use rayon::ThreadPoolBuilder;
use rayon::prelude::*;
use serde::{Deserialize, Serialize};

use frigg_scip_codec::{
    ReadText, Resolver, SCIP_SYMBOL_ROLE_DEFINITION, ScipDocument, ScipOccurrence, ScipRange,
    ScipRelationship, ScipSymbol, ScipSymbolKind, TakeDocument, put_document,
};

use super::declarations::{
    FileDeclarations, Impl, Item, ItemId, ItemKind, OUTSIDE, Position, Project, ProjectFile,
    ProjectView, Question, Shape, TypeExpr, standard_library_sources,
};
use super::resolver::{ResolvedNames, Target, resolve_file};
use super::skeleton::parse_blood_declarations;
use super::{is_blood_manifest_path, is_blood_path, last_segment, path_prefix, starts_uppercase};

/// Public standard library declarations. The adjacent `update.sh` records their source.
const STANDARD_LIBRARY: &str = include_str!("../std/std.sig");

thread_local! {
    static PARSER: RefCell<frigg_syntax::Parser> = RefCell::new(crate::parser());
}

/// Bound temporary declarations and encoded documents per parallel batch.
const FILES_AT_ONCE: usize = 256;
/// Recursive expression resolution needs extra worker stack for deeply nested source.
const STACK_BYTES: usize = 16 << 20;

/// Skip longer paths because SCIP symbols repeat file and package paths.
const MAX_PATH_BYTES: usize = 512;
/// Fixed plus per-source-byte budget for repeated qualified names. Over-budget
/// documents keep only the file definition and count as unfinished.
const SYMBOL_BYTES: usize = 1 << 16;
const SYMBOL_BYTES_PER_BYTE: usize = 64;
/// Reject oversized cached state before decoding, relative to file count and total source bytes.
const MAX_STATE_BYTES_PER_FILE: u64 = 64 << 10;
const MAX_STATE_BYTES_PER_BYTE: u64 = 64;

/// Indexes Blood sources with a two-pass incremental [`Resolver`]. The nearest
/// `package.blood` sets the package for name lookup and symbol identity. The
/// manifest gets a document for its entry point, but `workspace.blood` and
/// paths over 512 bytes are skipped.
pub struct Blood;

impl Resolver for Blood {
    fn name(&self) -> &'static str {
        "blood"
    }

    /// Bump for resolver, grammar or state changes that affect results for identical sources.
    fn version(&self) -> u64 {
        27
    }

    fn role_of(&self, path: &str) -> Option<Role> {
        let file = Path::new(path);
        if path.len() > MAX_PATH_BYTES || !is_blood_path(file) {
            return None;
        }
        // Only package manifests can name source entry points; skip workspace metadata.
        let is_source = !is_blood_manifest_path(file) || file.ends_with("package.blood");
        is_source.then_some(Role::Source)
    }

    fn open_symbol(&self, name: &str) -> String {
        format!("{OPEN_PREFIX}blood . {name}.")
    }

    fn outside_symbol(&self, name: &str) -> String {
        outside_symbol(name)
    }

    /// Open references must not fall back to a same-named project declaration.
    fn can_guess(&self, _guess: &Guess<'_>) -> bool {
        false
    }

    /// External references remain external even when a project declaration shares the name.
    fn is_sure_of_outside(&self, _written: &str) -> bool {
        true
    }

    /// Keep declarations recovered from syntax errors. Unreadable files and files over
    /// the declaration limit yield no document but may still hide project names. A read
    /// failure or edit between passes omits the document and forces a retry next run.
    fn update(
        &self,
        threads: usize,
        files: &[File],
        read: ReadText<'_>,
        earlier: Option<&[u8]>,
        take: TakeDocument<'_>,
    ) -> io::Result<(Vec<u8>, Summary)> {
        let pool = ThreadPoolBuilder::new()
            .num_threads(threads)
            .stack_size(STACK_BYTES)
            .build()
            .map_err(io::Error::other)?;
        pool.install(|| {
            let earlier = earlier.and_then(|state| EarlierState::read(state, files));
            update(files, read, earlier, take)
        })
    }
}

/// File identity and resolution dependencies persisted separately from declarations.
#[derive(Debug, Serialize, Deserialize)]
struct FileRecord<'r> {
    path: Cow<'r, str>,
    /// See [`File::signature`].
    signature: u64,
    /// Hash of the text.
    content: Cow<'r, str>,
    /// Project lookup keys, including misses that a new declaration could satisfy.
    questions: Cow<'r, [Question]>,
    /// Fingerprint of the answers.
    answers: u64,
}

impl FileRecord<'_> {
    /// Refreshes the signature without duplicating unchanged content and dependency data.
    fn for_file<'r>(&'r self, file: &File) -> FileRecord<'r> {
        FileRecord {
            path: Cow::Borrowed(&self.path),
            signature: file.signature,
            content: Cow::Borrowed(&self.content),
            questions: Cow::Borrowed(&self.questions),
            answers: self.answers,
        }
    }
}

struct EarlierFile<'e> {
    record: FileRecord<'e>,
    declarations: &'e str,
    /// Equal signatures can hide swapped files, so require a content check in that case.
    has_twin: bool,
}

impl EarlierFile<'_> {
    fn is_untouched(&self, file: &File) -> bool {
        self.record.signature == file.signature && !self.has_twin
    }
}

/// Previous package roots and reusable records keyed by path.
#[derive(Default)]
struct EarlierState<'e> {
    packages: Vec<Cow<'e, str>>,
    /// Includes unreadable files without reusable records.
    count: usize,
    files: HashMap<String, EarlierFile<'e>>,
}

impl<'e> EarlierState<'e> {
    /// Rejects oversized state, checksum mismatches and malformed records. Declaration
    /// payloads remain borrowed until a file needs them.
    fn read(state: &'e [u8], files: &[File]) -> Option<Self> {
        let most_bytes = files.iter().fold(MAX_STATE_BYTES_PER_FILE, |sum, file| {
            let bytes = file.bytes.saturating_mul(MAX_STATE_BYTES_PER_BYTE);
            sum.saturating_add(bytes)
                .saturating_add(MAX_STATE_BYTES_PER_FILE)
        });
        let (state, hash) = state.split_last_chunk::<{ blake3::OUT_LEN }>()?;
        if state.len() as u64 > most_bytes || blake3::hash(state).as_bytes() != hash {
            return None;
        }
        let lines = std::str::from_utf8(state).ok()?.lines().collect::<Vec<_>>();
        let (packages, lines) = lines.split_first()?;
        let (declarations, records) = lines.split_at(lines.len() / 2);
        let files = records.par_iter().zip(declarations);
        let files = files.map(|(record, declarations)| {
            let record: Option<FileRecord<'_>> = serde_json::from_str(record).ok()?;
            Some(record.map(|record| EarlierFile {
                record,
                declarations,
                has_twin: false,
            }))
        });
        let files: Vec<_> = files.collect::<Option<_>>()?;
        let mut alike = HashMap::<_, u32>::new();
        for file in files.iter().flatten() {
            *alike.entry(file.record.signature).or_default() += 1;
        }
        let files = files.into_iter().flatten().map(|mut file| {
            file.has_twin = alike[&file.record.signature] > 1;
            (file.record.path.to_string(), file)
        });
        let (packages, count) = serde_json::from_str(packages).ok()?;
        Some(Self {
            packages,
            count,
            files: files.collect(),
        })
    }

    /// The unchanged fast path requires matching package roots, paths and file contents.
    fn has_same_texts(
        &self,
        packages: &[Cow<'_, str>],
        files: &[&File],
        read: ReadText<'_>,
    ) -> bool {
        self.packages == packages
            && self.count == files.len()
            && files.par_iter().all(|file| {
                let is_same = |earlier: &EarlierFile<'_>| {
                    earlier.is_untouched(file)
                        || read(&file.path)
                            .is_some_and(|text| content_hash(&text) == earlier.record.content)
                };
                self.files.get(&file.path).is_some_and(is_same)
            })
    }
}

/// State layout: package roots and file count, declaration lines, corresponding
/// [`FileRecord`] lines, then a checksum. A `null` record forces a reread.
struct StateWriter(Vec<u8>);

impl StateWriter {
    fn new(packages: &[Cow<'_, str>], files: usize) -> io::Result<Self> {
        let mut state = Self(Vec::new());
        state.add(&(packages, files))?;
        Ok(state)
    }

    fn add_declarations(&mut self, declarations: &str) {
        self.0.extend_from_slice(declarations.as_bytes());
        self.0.push(b'\n');
    }

    fn add(&mut self, value: &impl Serialize) -> io::Result<()> {
        serde_json::to_writer(&mut self.0, value)?;
        self.0.push(b'\n');
        Ok(())
    }

    fn finish(mut self) -> Vec<u8> {
        let hash = blake3::hash(&self.0);
        self.0.extend_from_slice(hash.as_bytes());
        self.0
    }
}

/// Source identity captured during declaration collection.
struct Source<'e> {
    file: &'e File,
    /// Hash of the text.
    content: Cow<'e, str>,
    /// Present only when the previous declarations were reusable.
    earlier: Option<&'e EarlierFile<'e>>,
}

/// Determines whether to retain, replace or omit a file's document.
enum Names<'e> {
    /// Unchanged text and dependency fingerprint.
    Kept(&'e FileRecord<'e>),
    Resolved(Resolved),
    /// A change or read failure between passes invalidates the positions. Retry next run.
    Unknown,
}

struct Resolved {
    document: Vec<u8>,
    questions: Vec<Question>,
    answers: u64,
    is_unfinished: bool,
}

fn update(
    files: &[File],
    read: ReadText<'_>,
    earlier: Option<EarlierState<'_>>,
    take: TakeDocument<'_>,
) -> io::Result<(Vec<u8>, Summary)> {
    let files = files.iter();
    let files = files.filter(|file| Blood.role_of(&file.path).is_some());
    let files = files.collect::<Vec<_>>();
    let manifests = files.iter();
    let manifests = manifests.filter(|file| is_blood_manifest_path(Path::new(&file.path)));
    let packages = manifests
        .map(|file| {
            file.path
                .rsplit_once('/')
                .map_or("", |(package, _)| package)
        })
        .map(Cow::Borrowed)
        .collect::<Vec<_>>();
    let mut summary = Summary {
        files: files.len(),
        ..Summary::default()
    };
    let mut state = StateWriter::new(&packages, files.len())?;
    if let Some(earlier) = &earlier
        && earlier.has_same_texts(&packages, &files, read)
    {
        summary.is_unchanged = true;
        let earlier = files.iter().map(|file| (file, &earlier.files[&file.path]));
        for (_, earlier) in earlier.clone() {
            state.add_declarations(earlier.declarations);
        }
        for (file, earlier) in earlier {
            state.add(&earlier.record.for_file(file))?;
        }
        return Ok((state.finish(), summary));
    }
    let earlier = earlier.unwrap_or_default();

    let packages = packages.iter().map(|package| Arc::from(&**package));
    let packages = packages.collect::<HashSet<Arc<str>>>();
    let (declared, standard_library) = rayon::join(
        || -> io::Result<_> {
            let (mut sources, mut declared) = (Vec::new(), Vec::new());
            for files in files.chunks(FILES_AT_ONCE) {
                let read = files
                    .par_iter()
                    .map(|file| read_declarations(file, earlier.files.get(&file.path), read));
                let read = read.collect::<io::Result<Vec<_>>>()?;
                for (file, read) in files.iter().zip(read) {
                    let Some((source, declarations, written)) = read else {
                        summary.unfinished += 1;
                        continue;
                    };
                    state.add_declarations(&written);
                    let path = file.path.clone();
                    let package = package_of(&path, &packages);
                    sources.push(source);
                    declared.push((ProjectFile { path, package }, declarations));
                }
            }
            Ok((sources, declared))
        },
        || {
            let parts = standard_library_sources(STANDARD_LIBRARY);
            let parts = parts.par_iter().map(|source| {
                parse(source, |source, root| {
                    FileDeclarations::collect(source, root)
                })
            });
            parts.collect::<io::Result<Vec<_>>>()
        },
    );
    let (sources, declared) = declared?;
    let project = Project::new(declared, standard_library?, summary.unfinished > 0);

    for (chunk, sources) in sources.chunks(FILES_AT_ONCE).enumerate() {
        let first = chunk * FILES_AT_ONCE;
        // Start the largest parses first. Workers pull one file at a time so adjacent
        // large files don't strand the rest of the pool at the end of a batch.
        let mut jobs = sources.iter().enumerate().collect::<Vec<_>>();
        jobs.sort_unstable_by_key(|(_, source)| std::cmp::Reverse(source.file.bytes));
        let resolved = jobs.into_iter().par_bridge().map(|(number, source)| {
            let names = resolve_source(&project, (first + number) as u32, source, read)?;
            Ok((number, names))
        });
        let mut resolved = resolved.collect::<io::Result<Vec<_>>>()?;
        // Both the document stream and the state records follow declaration order.
        resolved.sort_unstable_by_key(|(number, _)| *number);
        for (number, resolved) in resolved {
            let source = &sources[number];
            let file = source.file;
            summary.read += usize::from(source.earlier.is_none());
            let record = match resolved {
                Names::Resolved(resolved) => {
                    summary.resolved += 1;
                    summary.unfinished += usize::from(resolved.is_unfinished);
                    take(&file.path, Some(resolved.document))?;
                    Some(FileRecord {
                        path: Cow::Borrowed(&file.path),
                        signature: file.signature,
                        content: Cow::Borrowed(&source.content),
                        questions: Cow::Owned(resolved.questions),
                        answers: resolved.answers,
                    })
                }
                Names::Kept(record) => {
                    take(&file.path, None)?;
                    Some(record.for_file(file))
                }
                Names::Unknown => None,
            };
            state.add(&record)?;
        }
    }
    let (state, ()) = rayon::join(|| state.finish(), || project.free());
    Ok((state, summary))
}

/// Reuses validated declarations on a unique signature or content match. Returns
/// their serialized form alongside the parsed declarations for the next state.
fn read_declarations<'e>(
    file: &'e File,
    earlier: Option<&'e EarlierFile<'e>>,
    read: ReadText<'_>,
) -> io::Result<Option<(Source<'e>, FileDeclarations, Cow<'e, str>)>> {
    let keep = |earlier: &'e EarlierFile<'e>| {
        let declarations = FileDeclarations::from_state(earlier.declarations)?;
        let source = Source {
            file,
            content: Cow::Borrowed(&earlier.record.content),
            earlier: Some(earlier),
        };
        Some((source, declarations, earlier.declarations.into()))
    };
    let untouched = earlier.filter(|earlier| earlier.is_untouched(file));
    if let Some(kept) = untouched.and_then(keep) {
        return Ok(Some(kept));
    }
    let Some(text) = read(&file.path) else {
        return Ok(None);
    };
    let content = content_hash(&text);
    let unchanged = earlier.filter(|earlier| earlier.record.content == content);
    if let Some(kept) = unchanged.and_then(keep) {
        return Ok(Some(kept));
    }
    let tree = PARSER
        .with_borrow_mut(|parser| parse_blood_declarations(parser, &text))
        .ok_or_else(|| {
            io::Error::other("internal error: the Blood parser returned no syntax tree")
        })?;
    let declarations = FileDeclarations::collect(&text, tree.root_node());
    if declarations.are_too_many() {
        return Ok(None);
    }
    let written = serde_json::to_string(&declarations)?;
    let source = Source {
        file,
        content: content.into(),
        earlier: None,
    };
    Ok(Some((source, declarations, written.into())))
}

fn content_hash(text: &str) -> String {
    blake3::hash(text.as_bytes()).to_hex().to_string()
}

fn resolve_source<'e>(
    project: &Project,
    file: u32,
    source: &Source<'e>,
    read: ReadText<'_>,
) -> io::Result<Names<'e>> {
    if let Some(EarlierFile { record, .. }) = source.earlier
        && project.fingerprint_for(file, &record.questions) == record.answers
    {
        return Ok(Names::Kept(record));
    }
    let text = read(&source.file.path).filter(|text| content_hash(text) == source.content);
    let Some(text) = text else {
        return Ok(Names::Unknown);
    };
    let view = ProjectView::new(project, file);
    let is_manifest = is_blood_manifest_path(Path::new(&source.file.path));
    let names = parse(&text, |text, root| {
        resolve_file(&view, text, root, is_manifest)
    })?;
    // Building symbols also records dependencies, such as whether a repeated
    // name needs its file path. Finalize the fingerprint only after emission.
    let document = document(project, &view, &names, text.len());
    let is_unfinished = names.is_unfinished || document.is_none();
    let document =
        document.unwrap_or_else(|| encoded(&project.file(file).path, Vec::new(), Vec::new()));
    let (questions, answers) = view.into_questions();
    Ok(Names::Resolved(Resolved {
        document,
        questions,
        answers,
        is_unfinished,
    }))
}

fn parse<T>(source: &str, read: impl FnOnce(&str, frigg_syntax::Node<'_>) -> T) -> io::Result<T> {
    let tree = PARSER
        .with_borrow_mut(|parser| parser.parse(source))
        .ok_or_else(|| {
            io::Error::other("internal error: the Blood parser returned no syntax tree")
        })?;
    Ok(read(source, tree.root_node()))
}

/// Nearest enclosing package directory, defaulting to the repository root (`""`).
fn package_of(path: &str, packages: &HashSet<Arc<str>>) -> Arc<str> {
    let mut inside = path;
    while let Some((directory, _)) = inside.rsplit_once('/') {
        if let Some(package) = packages.get(directory) {
            return package.clone();
        }
        inside = directory;
    }
    Arc::default()
}

fn outside_symbol(name: &str) -> String {
    format!("{OUTSIDE_PREFIX}blood . {name}.")
}

/// Returns `None` if either generated symbols or repeated occurrence names exceed the budget.
fn document(
    project: &Project,
    view: &ProjectView<'_>,
    names: &ResolvedNames,
    source_bytes: usize,
) -> Option<Vec<u8>> {
    let most_bytes = SYMBOL_BYTES + SYMBOL_BYTES_PER_BYTE * source_bytes;
    let symbols = SymbolStrings::new(project, view, most_bytes);
    let mut definitions = symbols.definitions();
    let project_definitions = definitions.len();
    definitions.reserve(names.locals.len());
    for (number, local) in (0..).zip(&names.locals) {
        definitions.push(Definition {
            symbol: symbols.target(Target::Local(number)),
            display_name: &local.name,
            kind: local.kind,
            position: local.position,
            implements: Vec::new(),
            type_of: None,
        });
    }
    let mut references = HashMap::new();
    for site in &names.sites {
        if symbols.are_too_long() {
            return None;
        }
        references
            .entry(site.target)
            .or_insert_with(|| match site.target {
                Target::Local(number) => {
                    // Charge the first reference even though it shares the definition's spelling.
                    let local = &definitions[project_definitions + number as usize];
                    Cow::Borrowed(symbols.count(local.symbol.as_str()))
                }
                target => Cow::Owned(symbols.target(target)),
            });
    }
    let unsettled = names.unsettled.iter();
    let unsettled = unsettled.map(|(position, name)| (*position, Blood.open_symbol(name)));
    let outside = names.outside.iter();
    let outside = outside.map(|(position, name)| (*position, outside_symbol(name)));
    let undeclared = unsettled.chain(outside).collect::<Vec<_>>();
    let occurrence = |symbol, position: Position, symbol_roles| ScipOccurrence {
        symbol,
        range: ScipRange::on_line(
            position.line,
            position.column,
            position.column.saturating_add(position.length),
        ),
        symbol_roles,
    };
    let roles = SCIP_SYMBOL_ROLE_DEFINITION;
    let mut declared = definitions
        .iter()
        .map(|definition| occurrence(definition.symbol.as_str(), definition.position, roles));
    let mut occurrences = Vec::with_capacity(
        1 + definitions.len() + names.alternatives.len() + names.sites.len() + undeclared.len(),
    );
    occurrences.extend(declared.by_ref().take(project_definitions));
    let sites = names.sites.iter();
    occurrences.extend(sites.map(|site| occurrence(&references[&site.target], site.position, 0)));
    // A destructuring shorthand has a field use and a local definition at the same range.
    // Keep the field first so recovery deduplication retains both, but drops fallback names.
    occurrences.extend(declared);
    for &(number, position) in &names.alternatives {
        let local = &definitions[project_definitions + number as usize];
        occurrences.push(occurrence(&local.symbol, position, roles));
    }
    occurrences.extend(
        undeclared
            .iter()
            .map(|(position, symbol)| occurrence(symbol, *position, 0)),
    );
    occurrences
        .sort_by_key(|occurrence| (occurrence.range.start_line, occurrence.range.start_column));
    // At overlapping recovery sites, prefer definitions over uses and external names last.
    occurrences.dedup_by(|used, declared| {
        used.range == declared.range
            && (declared.symbol_roles == SCIP_SYMBOL_ROLE_DEFINITION
                && used.symbol_roles != SCIP_SYMBOL_ROLE_DEFINITION
                || used.symbol.starts_with(OUTSIDE_PREFIX))
    });
    let used = occurrences.iter().map(|occurrence| occurrence.symbol.len());
    if symbols.are_too_long() || used.sum::<usize>() > most_bytes {
        return None;
    }

    let relationships = definitions
        .iter()
        .map(|definition| {
            let related = definition.implements.iter().map(|symbol| ScipRelationship {
                symbol,
                is_implementation: true,
                ..ScipRelationship::default()
            });
            let typed = definition.type_of.iter().map(|symbol| ScipRelationship {
                symbol,
                is_type_definition: true,
                ..ScipRelationship::default()
            });
            related.chain(typed).collect::<Vec<_>>()
        })
        .collect::<Vec<_>>();
    let mut described = Vec::with_capacity(1 + definitions.len());
    described.extend(
        definitions
            .iter()
            .zip(&relationships)
            .map(|(definition, relationships)| ScipSymbol {
                symbol: &definition.symbol,
                display_name: definition.display_name,
                kind: definition.kind,
                relationships,
            }),
    );
    let path = &project.file(view.file).path;
    Some(encoded(path, occurrences, described))
}

/// Always emit the file definition first, even when no other symbols fit.
fn encoded(
    path: &str,
    occurrences: Vec<ScipOccurrence<'_>>,
    symbols: Vec<ScipSymbol<'_>>,
) -> Vec<u8> {
    let file = format!("{SYMBOL_PREFIX}blood . . {}", quoted(path));
    // The file marker must not participate in recovery deduplication at (0, 0).
    let mut occurrences = occurrences;
    occurrences.insert(
        0,
        ScipOccurrence {
            symbol: &file,
            range: ScipRange::on_line(0, 0, 0),
            symbol_roles: SCIP_SYMBOL_ROLE_DEFINITION,
        },
    );
    let mut symbols = symbols;
    symbols.insert(
        0,
        ScipSymbol {
            symbol: &file,
            display_name: path.rsplit('/').next().unwrap_or_default(),
            kind: ScipSymbolKind::File,
            relationships: &[],
        },
    );
    let document = ScipDocument {
        language: "blood",
        relative_path: path,
        occurrences: &occurrences,
        symbols: &symbols,
    };
    let mut encoded = Vec::new();
    put_document(&mut encoded, &document);
    encoded
}

/// Escapes embedded backticks in a SCIP file descriptor.
fn quoted(path: &str) -> String {
    format!("`{}`/", path.replace('`', "``"))
}

struct Definition<'a> {
    symbol: String,
    display_name: &'a str,
    kind: ScipSymbolKind,
    position: Position,
    implements: Vec<String>,
    type_of: Option<String>,
}

/// Names declarations in SCIP syntax: `frigg blood <package directory> . shop/Line#total().`
struct SymbolStrings<'a> {
    project: &'a Project,
    view: &'a ProjectView<'a>,
    /// File-local mapping from implementation functions to enclosing impls.
    impls: HashMap<ItemId, &'a Impl>,
    bytes_left: Cell<usize>,
}

impl<'a> SymbolStrings<'a> {
    fn new(project: &'a Project, view: &'a ProjectView<'a>, most_bytes: usize) -> Self {
        let impls = view.impls_in_file().iter();
        // For nested impls from error recovery, the later, inner impl wins.
        let functions = impls.flat_map(|declared| declared.functions.clone().zip(repeat(declared)));
        Self {
            project,
            view,
            impls: functions.collect(),
            bytes_left: Cell::new(most_bytes),
        }
    }

    fn are_too_long(&self) -> bool {
        self.bytes_left.get() == 0
    }

    fn count<T: AsRef<str>>(&self, symbol: T) -> T {
        let bytes_left = self.bytes_left.get().saturating_sub(symbol.as_ref().len());
        self.bytes_left.set(bytes_left);
        symbol
    }

    fn package(&self, file: u32) -> Cow<'_, str> {
        match &*self.project.file(file).package {
            "" => Cow::Borrowed("."),
            // SCIP doubles spaces within a package name to distinguish them from separators.
            directory if directory.contains(' ') => Cow::Owned(directory.replace(' ', "  ")),
            directory => Cow::Borrowed(directory),
        }
    }

    fn file(&self, file: u32) -> String {
        quoted(&self.project.file(file).path)
    }

    fn item(&self, id: ItemId) -> String {
        let item = self.view.item(id);
        let mut known_by = &*item.name;
        if item.kind == ItemKind::Implementation {
            // Impl functions are only referenced within their own file.
            if let Some(declared) = self.impls.get(&id) {
                let name = last_segment(&item.name);
                return format!("{}{name}().", self.implementation(declared));
            }
            known_by = path_prefix(&item.name);
        }
        // File paths disambiguate repeated names across independent programs.
        let file = self
            .view
            .is_repeated(known_by)
            .then(|| self.file(item.file));
        let file = file.as_deref().unwrap_or_default();
        let package = self.package(item.file);
        let prefix = [SYMBOL_PREFIX, "blood ", &package, " . ", file];
        let prefix_bytes = prefix.iter().map(|part| part.len()).sum::<usize>();
        let mut symbol = String::with_capacity(prefix_bytes + item.name.len() + "().".len());
        symbol.extend(prefix);
        let mut segments = item.name.split('.').peekable();
        while let Some(segment) = segments.next() {
            symbol.push_str(segment);
            symbol.push_str(match (segments.peek(), item.kind) {
                (Some(_), _) if starts_uppercase(segment) => "#",
                (Some(_), _) => "/",
                (None, ItemKind::Function) => "().",
                // Distinguish layer operations from same-named free functions.
                (None, ItemKind::Implementation) => "(layer).",
                (None, ItemKind::Const) => ".",
                (None, _) => "#",
            });
        }
        self.count(symbol)
    }

    fn implementation(&self, declared: &Impl) -> String {
        self.count(format!(
            "{SYMBOL_PREFIX}blood {} . {}`{}`#",
            self.package(declared.file),
            self.file(declared.file),
            declared.written.replace('`', "``")
        ))
    }

    fn target(&self, target: Target) -> String {
        let variant = |id: ItemId, variant: u32| match &self.view.item(id).shape {
            Shape::Variants(variants) => &variants[variant as usize],
            _ => unreachable!("only enums have variants"),
        };
        match target {
            Target::Local(number) => self.count(format!("local {number}")),
            Target::Item(id) => self.item(id),
            Target::Variant(id, number) => {
                format!("{}{}.", self.item(id), variant(id, number).name)
            }
            Target::Field(id, field) => match &self.view.item(id).shape {
                Shape::Fields(fields) => {
                    format!("{}{}.", self.item(id), fields[field as usize].name)
                }
                _ => unreachable!("only structs and layers have fields"),
            },
            Target::VariantField(id, number, field) => {
                let variant = variant(id, number);
                let field = &variant.fields[field as usize].name;
                format!("{}{}#{field}.", self.item(id), variant.name)
            }
        }
    }

    fn definitions(&self) -> Vec<Definition<'a>> {
        let items = self.view.items_in_file();
        let mut definitions = Vec::with_capacity(items.len());
        for id in items {
            if self.are_too_long() {
                break;
            }
            self.add_item(id, self.view.item(id), &mut definitions);
        }
        for declared in self.view.impls_in_file() {
            if self.are_too_long() {
                break;
            }
            let implementing = match &declared.implementing {
                TypeExpr::Item(id, _) => self.in_project(*id),
                _ => None,
            };
            definitions.push(Definition {
                symbol: self.implementation(declared),
                display_name: &declared.written,
                kind: ScipSymbolKind::Instance,
                position: declared.keyword,
                implements: self.implemented(std::slice::from_ref(&declared.implemented)),
                type_of: implementing,
            });
        }
        definitions
    }

    fn add_item(&self, id: ItemId, item: &'a Item, definitions: &mut Vec<Definition<'a>>) {
        let kind = match item.kind {
            ItemKind::Implementation => ScipSymbolKind::Method,
            ItemKind::Function => match item.name.rsplit('.').nth(1) {
                Some(owner) if starts_uppercase(owner) => ScipSymbolKind::Method,
                _ => ScipSymbolKind::Function,
            },
            ItemKind::Struct => ScipSymbolKind::Struct,
            ItemKind::Enum => ScipSymbolKind::Enum,
            ItemKind::Trait => ScipSymbolKind::Trait,
            ItemKind::Alias => ScipSymbolKind::TypeAlias,
            ItemKind::Const => ScipSymbolKind::Constant,
            ItemKind::Service => ScipSymbolKind::Interface,
            ItemKind::Layer => ScipSymbolKind::Class,
        };
        let mut define = |target, name: &'a str, kind, position, implements| {
            definitions.push(Definition {
                symbol: self.target(target),
                display_name: name,
                kind,
                position,
                implements,
                type_of: None,
            });
        };
        let name = last_segment(&item.name);
        let implements = match item.kind {
            ItemKind::Implementation => {
                let implemented = match self.impls.get(&id) {
                    Some(declared) => self.function_of(&declared.implemented, name),
                    None => self.service_operation(item),
                };
                implemented.into_iter().collect()
            }
            _ => self.implemented(&item.implements),
        };
        define(Target::Item(id), name, kind, item.position, implements);
        match &item.shape {
            Shape::Fields(fields) if item.kind == ItemKind::Struct => {
                for (index, field) in (0..).zip(fields) {
                    if self.are_too_long() {
                        break;
                    }
                    let target = Target::Field(id, index);
                    let kind = ScipSymbolKind::Field;
                    define(target, &field.name, kind, field.position, Vec::new());
                }
            }
            Shape::Variants(variants) => {
                for (number, variant) in (0..).zip(variants) {
                    if self.are_too_long() {
                        break;
                    }
                    let target = Target::Variant(id, number);
                    let kind = ScipSymbolKind::EnumMember;
                    define(target, &variant.name, kind, variant.position, Vec::new());
                    let fields = (0..).zip(&variant.fields);
                    for (index, field) in fields.filter(|(_, field)| !field.name.is_empty()) {
                        let target = Target::VariantField(id, number, index);
                        let kind = ScipSymbolKind::Field;
                        define(target, &field.name, kind, field.position, Vec::new());
                    }
                }
            }
            _ => {}
        }
    }

    fn in_project(&self, id: ItemId) -> Option<String> {
        (self.view.item(id).file != OUTSIDE).then(|| self.item(id))
    }

    fn implemented(&self, types: &[TypeExpr]) -> Vec<String> {
        let types = types.iter().take_while(|_| !self.are_too_long());
        let items = types.filter_map(|implemented| match implemented {
            TypeExpr::Item(id, _) => self.in_project(*id),
            _ => None,
        });
        items.collect()
    }

    /// First matching service operation implemented by this layer member.
    fn service_operation(&self, item: &Item) -> Option<String> {
        let (owner, operation) = item.name.rsplit_once('.')?;
        let layer = self.view.item(self.view.find(owner).item()?);
        if layer.kind != ItemKind::Layer {
            return None;
        }
        layer
            .implements
            .iter()
            .find_map(|service| self.function_of(service, operation))
    }

    fn function_of(&self, owner: &TypeExpr, name: &str) -> Option<String> {
        let TypeExpr::Item(id, _) = owner else {
            return None;
        };
        let found = self.view.find_member(&self.view.item(*id).name, name);
        self.in_project(found.item()?)
    }
}

#[cfg(test)]
#[path = "state_tests.rs"]
mod state_tests;
