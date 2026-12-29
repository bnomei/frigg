//! Finds what the names of a Blood project refer to, for the index that Frigg makes itself. It needs
//! no Blood toolchain.
//!
//! A project is read in two steps: first the declarations of every file, then the names in it. The
//! state of a run keeps the declarations, and what the names of each file depend on. With it the next
//! run reads only the files that changed, and resolves only those in which a name can mean something
//! else now.

use std::borrow::Cow;
use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::io;
use std::iter::repeat;
use std::path::Path;
use std::sync::Arc;

use frigg_scip::{File, Guess, OPEN_PREFIX, OUTSIDE_PREFIX, Role, SYMBOL_PREFIX, Summary};
use rayon::ThreadPoolBuilder;
use rayon::prelude::*;
use serde::{Deserialize, Serialize};

use crate::domain::{FriggError, FriggResult};
use crate::graph::SCIP_SYMBOL_ROLE_DEFINITION;
use crate::graph::scip::{
    ScipDocument, ScipOccurrence, ScipRange, ScipRelationship, ScipSymbol, ScipSymbolKind,
    put_document,
};

use super::super::registry::{SymbolLanguage, parser_for_language};
use super::super::resolvers::{ReadText, Resolver, TakeDocument};
use super::declarations::{
    FileDeclarations, Impl, Item, ItemId, ItemKind, OUTSIDE, Position, Project, ProjectFile,
    ProjectView, Question, Shape, TypeExpr, standard_library_sources,
};
use super::resolver::{ResolvedNames, Target, resolve_file};
use super::skeleton::parse_blood_declarations;
use super::{is_blood_manifest_path, is_blood_path, last_segment, path_prefix, starts_uppercase};

/// Public declarations of the standard library. `update.sh` next to it names the source.
const STANDARD_LIBRARY: &str = include_str!("../../../vendor-grammars/tree-sitter-blood/std.sig");

/// Files that are resolved before their documents are handed over.
const FILES_AT_ONCE: usize = 256;
const STACK_BYTES: usize = 16 << 20;

/// A file with a longer path is left out. Symbols contain the paths of packages and files.
const MAX_PATH_BYTES: usize = 512;
/// The symbols of a file can take this many bytes, and more for each byte of the file. They repeat
/// all names around them, so without a limit a small file can fill the disk. A file above it has an
/// empty document. Of 8,159 real files none takes more than a tenth.
const SYMBOL_BYTES: usize = 1 << 16;
const SYMBOL_BYTES_PER_BYTE: usize = 64;
/// A larger state is not from Frigg: for each file, and for each byte in it.
const MAX_STATE_BYTES_PER_FILE: u64 = 64 << 10;
const MAX_STATE_BYTES_PER_BYTE: u64 = 64;

/// Resolves the names in Blood code.
pub(crate) struct Blood;

impl Resolver for Blood {
    fn name(&self) -> &'static str {
        "blood"
    }

    /// Raise this when a change to the resolver, the grammar or the state gives other results for the
    /// same sources. A new version of Frigg does the same.
    fn version(&self) -> u64 {
        11
    }

    fn role_of(&self, path: &str) -> Option<Role> {
        let file = Path::new(path);
        if path.len() > MAX_PATH_BYTES || !is_blood_path(file) {
            return None;
        }
        // What a workspace says does not change what names mean, and has none itself.
        let is_source = !is_blood_manifest_path(file) || file.ends_with("package.blood");
        is_source.then_some(Role::Source)
    }

    fn open_symbol(&self, name: &str) -> String {
        format!("{OPEN_PREFIX}blood . {name}.")
    }

    fn outside_symbol(&self, name: &str) -> String {
        outside_symbol(name)
    }

    /// Open names hid none of the 9,098 references that Blood's language server knows in three
    /// projects, so a guess could only be wrong.
    fn can_guess(&self, _guess: &Guess<'_>) -> bool {
        false
    }

    /// Nine projects have 59,192 of these names that something there has too. When everything there
    /// that has such a name gets another one, with all references that Frigg knows, the compiler
    /// still accepts each of these places that it checks.
    fn is_sure_of_outside(&self, _written: &str) -> bool {
        true
    }

    /// Files that cannot be read, or that declare too much, have no document, and names that no other
    /// file declares stay unsettled. A file with syntax errors keeps everything that the parser recovers.
    fn update(
        &self,
        threads: usize,
        files: &[File],
        read: ReadText<'_>,
        earlier: Option<&[u8]>,
        take: TakeDocument<'_>,
    ) -> io::Result<(Vec<u8>, Summary)> {
        // The resolver follows how the source nests, which needs more stack than threads usually have.
        let pool = ThreadPoolBuilder::new()
            .num_threads(threads)
            .stack_size(STACK_BYTES)
            .build()
            .map_err(io::Error::other)?;
        let updated = pool.install(|| {
            let earlier = earlier.and_then(|state| EarlierState::read(state, files));
            update(files, read, earlier, take)
        });
        updated.map_err(io::Error::other)
    }
}

/// What the state holds about a file, besides its declarations.
#[derive(Debug, Serialize, Deserialize)]
struct FileRecord<'r> {
    path: Cow<'r, str>,
    /// See [`File::signature`].
    signature: u64,
    /// Hash of the text.
    content: Cow<'r, str>,
    /// What was asked about the project to resolve its names.
    questions: Cow<'r, [Question]>,
    /// Fingerprint of the answers.
    answers: u64,
}

impl FileRecord<'_> {
    /// The record of a file about which this one is still true.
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
    /// Whether another file had the same signature. The two can have changed places since.
    has_twin: bool,
}

impl EarlierFile<'_> {
    fn is_untouched(&self, file: &File) -> bool {
        self.record.signature == file.signature && !self.has_twin
    }
}

/// What an earlier run found out.
#[derive(Default)]
struct EarlierState<'e> {
    packages: Vec<Cow<'e, str>>,
    /// How many files there were, also without a record because nobody could read them.
    count: usize,
    files: HashMap<String, EarlierFile<'e>>,
}

impl<'e> EarlierState<'e> {
    /// Reads what [`StateWriter`] wrote. Returns `None` if it is damaged, or too large to be from
    /// Frigg.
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

    /// Whether the project has the same files with the same texts as before.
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

/// Writes the state: a line with the packages and the number of files, one for the declarations of
/// each file, one for each [`FileRecord`], and a hash. A file that has to be read again has no record,
/// but `null`.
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

/// A file before its names are resolved.
struct Source<'e> {
    file: &'e File,
    /// Hash of the text.
    content: Cow<'e, str>,
    /// Set if the text has not changed since the earlier run.
    earlier: Option<&'e EarlierFile<'e>>,
}

/// What a run finds out about the names of a file.
enum Names<'e> {
    /// They still mean what they meant before.
    Kept(&'e FileRecord<'e>),
    Resolved(Resolved),
    /// Since its declarations were read, the file has changed or cannot be read any more. The next
    /// run reads it again.
    Unknown,
}

/// The document of a file whose names were resolved.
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
) -> FriggResult<(Vec<u8>, Summary)> {
    let files = files.iter();
    let files = files.filter(|file| Blood.role_of(&file.path).is_some());
    let files = files.collect::<Vec<_>>();
    // The directory of a manifest is a package.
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
        || -> FriggResult<_> {
            let (mut sources, mut declared) = (Vec::new(), Vec::new());
            for files in files.chunks(FILES_AT_ONCE) {
                let read = files
                    .par_iter()
                    .map(|file| read_declarations(file, earlier.files.get(&file.path), read));
                let read = read.collect::<FriggResult<Vec<_>>>()?;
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
            parts.collect::<FriggResult<Vec<_>>>()
        },
    );
    let (sources, declared) = declared?;
    let project = Project::new(declared, standard_library?, summary.unfinished > 0);

    for (chunk, sources) in sources.chunks(FILES_AT_ONCE).enumerate() {
        let first = chunk * FILES_AT_ONCE;
        let resolved = sources.par_iter().enumerate().map(|(number, source)| {
            resolve_source(&project, (first + number) as u32, source, read)
        });
        let resolved = resolved.collect::<FriggResult<Vec<_>>>()?;
        for (source, resolved) in sources.iter().zip(resolved) {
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

/// Takes the declarations of a file from the earlier state, or from its text if that has changed. The
/// last value is how they are written in the state.
fn read_declarations<'e>(
    file: &'e File,
    earlier: Option<&'e EarlierFile<'e>>,
    read: ReadText<'_>,
) -> FriggResult<Option<(Source<'e>, FileDeclarations, Cow<'e, str>)>> {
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
    let tree = parse_blood_declarations(&text)?;
    let declarations = FileDeclarations::collect(&text, tree.root_node());
    if declarations.are_too_many() {
        return Ok(None);
    }
    let written = serde_json::to_string(&declarations).map_err(io::Error::from)?;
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
) -> FriggResult<Names<'e>> {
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
    let document = document(project, &view, &names, text.len());
    let is_unfinished = names.is_unfinished || document.is_none();
    let document = document.unwrap_or_else(|| encoded(&project.file(file).path, &[], &[]));
    let (questions, answers) = view.into_questions();
    Ok(Names::Resolved(Resolved {
        document,
        questions,
        answers,
        is_unfinished,
    }))
}

fn parse<T>(source: &str, read: impl FnOnce(&str, frigg_syntax::Node<'_>) -> T) -> FriggResult<T> {
    let mut parser = parser_for_language(SymbolLanguage::Blood)?;
    let tree = parser.parse(source).ok_or_else(|| {
        FriggError::Internal("the Blood parser returned no syntax tree".to_owned())
    })?;
    Ok(read(source, tree.root_node()))
}

/// The innermost package directory around a file, which is empty for the root.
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

/// The symbol of all places where this name means something outside the project.
fn outside_symbol(name: &str) -> String {
    format!("{OUTSIDE_PREFIX}blood . {name}.")
}

/// Encodes what the index says about a file, unless its symbols take too much space.
fn document(
    project: &Project,
    view: &ProjectView<'_>,
    names: &ResolvedNames,
    source_bytes: usize,
) -> Option<Vec<u8>> {
    let most_bytes = SYMBOL_BYTES + SYMBOL_BYTES_PER_BYTE * source_bytes;
    let symbols = SymbolStrings::new(project, view, most_bytes);
    let definitions = symbols.definitions();
    let mut references = HashMap::new();
    for site in &names.sites {
        if symbols.are_too_long() {
            return None;
        }
        references
            .entry(site.target)
            .or_insert_with(|| symbols.target(site.target));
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
    let mut occurrences = definitions
        .iter()
        .map(|definition| {
            let roles = SCIP_SYMBOL_ROLE_DEFINITION;
            occurrence(definition.symbol.as_str(), definition.position, roles)
        })
        .collect::<Vec<_>>();
    let sites = names.sites.iter();
    occurrences.extend(sites.map(|site| occurrence(&references[&site.target], site.position, 0)));
    occurrences.extend(
        undeclared
            .iter()
            .map(|(position, symbol)| occurrence(symbol, *position, 0)),
    );
    occurrences
        .sort_by_key(|occurrence| (occurrence.range.start_line, occurrence.range.start_column));
    // Next to a syntax error the name of a declaration can look like a use. Definitions come first,
    // and names from outside last.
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
    let described = definitions
        .iter()
        .zip(&relationships)
        .map(|(definition, relationships)| ScipSymbol {
            symbol: &definition.symbol,
            display_name: &definition.display_name,
            kind: definition.kind,
            relationships,
        })
        .collect::<Vec<_>>();
    let path = &project.file(view.file).path;
    Some(encoded(path, &occurrences, &described))
}

/// Encodes a document. Like all that Frigg makes itself, it begins with a definition of the file.
fn encoded(path: &str, occurrences: &[ScipOccurrence<'_>], symbols: &[ScipSymbol<'_>]) -> Vec<u8> {
    let file = format!("{SYMBOL_PREFIX}blood . . {}", quoted(path));
    let start = ScipOccurrence {
        symbol: &file,
        range: ScipRange::on_line(0, 0, 0),
        symbol_roles: SCIP_SYMBOL_ROLE_DEFINITION,
    };
    let described = ScipSymbol {
        symbol: &file,
        display_name: path.rsplit('/').next().unwrap_or_default(),
        kind: ScipSymbolKind::File,
        relationships: &[],
    };
    let document = ScipDocument {
        language: "blood",
        relative_path: path,
        occurrences: &[&[start], occurrences].concat(),
        symbols: &[&[described], symbols].concat(),
    };
    let mut encoded = Vec::new();
    put_document(&mut encoded, &document);
    encoded
}

/// How symbols write the path of a file.
fn quoted(path: &str) -> String {
    format!("`{}`/", path.replace('`', "``"))
}

struct Definition {
    symbol: String,
    display_name: String,
    kind: ScipSymbolKind,
    position: Position,
    implements: Vec<String>,
    type_of: Option<String>,
}

/// Names declarations in SCIP syntax: `frigg blood <package directory> . shop/Line#total().`
struct SymbolStrings<'a> {
    project: &'a Project,
    view: &'a ProjectView<'a>,
    /// The impl around each function of this file that is in one.
    impls: HashMap<ItemId, &'a Impl>,
    /// How many bytes the names of items in further symbols can take.
    bytes_left: Cell<usize>,
}

impl<'a> SymbolStrings<'a> {
    fn new(project: &'a Project, view: &'a ProjectView<'a>, most_bytes: usize) -> Self {
        let impls = view.impls_in_file().iter();
        // In a broken source one can be inside another. The inner one comes later and counts.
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

    fn count(&self, symbol: String) -> String {
        let bytes_left = self.bytes_left.get().saturating_sub(symbol.len());
        self.bytes_left.set(bytes_left);
        symbol
    }

    fn package(&self, file: u32) -> String {
        match &*self.project.file(file).package {
            "" => ".".to_owned(),
            // A space ends the package name, so SCIP doubles those inside it.
            directory => directory.replace(' ', "  "),
        }
    }

    fn file(&self, file: u32) -> String {
        quoted(&self.project.file(file).path)
    }

    fn item(&self, id: ItemId) -> String {
        let item = self.view.item(id);
        let mut known_by = &*item.name;
        if item.kind == ItemKind::Implementation {
            // No other file refers to a function in an impl.
            if let Some(declared) = self.impls.get(&id) {
                let name = last_segment(&item.name);
                return format!("{}{name}().", self.implementation(declared));
            }
            known_by = path_prefix(&item.name);
        }
        let mut symbol = format!("{SYMBOL_PREFIX}blood {} . ", self.package(item.file));
        // Programs that are built on their own can declare a name again.
        if self.view.is_repeated(known_by) {
            symbol.push_str(&self.file(item.file));
        }
        let mut segments = item.name.split('.').peekable();
        while let Some(segment) = segments.next() {
            symbol.push_str(segment);
            symbol.push_str(match (segments.peek(), item.kind) {
                (Some(_), _) if starts_uppercase(segment) => "#",
                (Some(_), _) => "/",
                (None, ItemKind::Function) => "().",
                // A function outside the layer can have the same name.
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

    fn definitions(&self) -> Vec<Definition> {
        let mut definitions = Vec::new();
        for id in self.view.items_in_file() {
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
                display_name: declared.written.to_string(),
                kind: ScipSymbolKind::Instance,
                position: declared.keyword,
                implements: self.implemented(std::slice::from_ref(&declared.implemented)),
                type_of: implementing,
            });
        }
        definitions
    }

    fn add_item(&self, id: ItemId, item: &Item, definitions: &mut Vec<Definition>) {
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
        let mut define = |target, name: &str, kind, position, implements| {
            definitions.push(Definition {
                symbol: self.target(target),
                display_name: name.to_owned(),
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

    /// The operation of a service that an operation of a layer carries out.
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

    /// The function that a trait or service in the project declares under this name.
    fn function_of(&self, owner: &TypeExpr, name: &str) -> Option<String> {
        let TypeExpr::Item(id, _) = owner else {
            return None;
        };
        let path = format!("{}.{name}", self.view.item(*id).name);
        self.in_project(self.view.find(&path).item()?)
    }
}
#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::super::MAX_DECLARATIONS;
    use super::*;
    use crate::graph::scip::{ScipMetadata, ScipWriter};
    use crate::graph::{ScipEncoding, ScipResourceBudgets, SymbolGraph};

    const CART: &str = "namespace shop.cart

pub const LIMIT: u8 = 3
pub struct Item { price: u64, tags: Vec<str> = [] }
pub struct Cart { items: Vec<Item> = [], count: u64 = 0 }
pub enum State { Open, Paid { by: str }, Failed(Item) }

pub trait Priced { fn total(p: Self) -> u64 }
impl Priced for Item { fn total(p: Item) -> u64 { p.price } }
impl Priced for Cart { fn total(c: Cart) -> u64 { c.count } }

pub fn Item.new(price: u64) -> Item { Item { price } }
pub fn Item.count(i: Item) -> u64 { i.tags.len() }
pub fn Cart.new() -> Cart { Cart {} }
pub fn Cart.find(c: Cart, price: u64) -> Option<Item> {
    for item in c.items { if item.price == price { return .Some(item.clone()) } }
    .None
}
";

    const MAIN: &str = "namespace shop

pub service Clock { fn now() -> u64 }
pub layer Fixed: Clock { fn now() -> u64 { 7 } }

fn limit(value: u8) -> u8 {
    match value {
        cart.LIMIT => 1,
        _ => 0,
    }
}

fn helper() -> u64 { 1 }

fn inferred() -> u64 {
    let list = Vec.new()
    list.push(cart.Item.new(4))
    let helper = 2
    let sum = 0
    for item in list { sum += item.total() + item.count() }
    list.sort_by_key({ item => item.count() })
    sum + list[0].tags.len() + helper
}

fn patterns(state: cart.State, basket: cart.Cart) -> u64 {
    if basket.find(3) is .Some(found) && found.price > 2 { return found.total() }
    match state {
        .Open => basket.total(),
        .Paid { by } => by.len(),
        .Failed(item) => item.price,
    }
}

fn ticks() -> u64 needs { Clock } { Clock.now() + helper() }

fn main() {
    let basket = cart.Cart { count: 2 }
    provide { Fixed } { let _ = ticks() + basket.count + inferred() }
    let _ = patterns(.Open, basket)
    let _ = limit(1)
}
";

    /// What a run found out, with all documents as Frigg keeps them.
    #[derive(Debug, Clone, PartialEq)]
    struct Run {
        documents: BTreeMap<String, Vec<u8>>,
        state: Vec<u8>,
    }

    /// Runs the resolver on files with a path and a text. The text is `None` if nobody can read it,
    /// and the signature of a file is its length, as if all had the same date.
    fn run(files: &[(&str, Option<&str>)], earlier: Option<&Run>) -> (Run, Summary) {
        let texts = files.iter().copied().collect::<BTreeMap<_, _>>();
        let read = |path: &str| texts[path].map(str::to_owned);
        run_with(&texts, &read, earlier)
    }

    fn run_with(
        texts: &BTreeMap<&str, Option<&str>>,
        read: ReadText<'_>,
        earlier: Option<&Run>,
    ) -> (Run, Summary) {
        let files = texts
            .iter()
            .filter(|(path, _)| Blood.role_of(path).is_some());
        let files = files.map(|(path, text)| {
            let bytes = text.map_or(0, str::len) as u64;
            File {
                path: (*path).to_owned(),
                bytes,
                signature: bytes,
            }
        });
        let files = files.collect::<Vec<_>>();
        let mut documents = BTreeMap::new();
        let state = earlier.map(|earlier| &*earlier.state);
        let updated = Blood.update(2, &files, read, state, &mut |path, document| {
            let document = document.or_else(|| earlier?.documents.get(path).cloned());
            let document = document.expect("a document that is kept should be there");
            documents.insert(path.to_owned(), document);
            Ok(())
        });
        let (state, summary) = updated.expect("nothing here can fail");
        if let Some(earlier) = earlier.filter(|_| summary.is_unchanged) {
            documents.clone_from(&earlier.documents);
        }
        (Run { documents, state }, summary)
    }

    struct Indexed {
        files: Vec<(&'static str, &'static str)>,
        graph: SymbolGraph,
    }

    impl Indexed {
        fn new(files: &[(&'static str, &'static str)]) -> Self {
            let texts = files.iter().map(|(path, text)| (*path, Some(*text)));
            let texts = texts.collect::<Vec<_>>();
            let metadata = ScipMetadata {
                tool_name: "frigg",
                tool_version: "0",
                project_root: "file:///shop",
            };
            let start = ScipWriter::new(Vec::new(), &metadata).and_then(ScipWriter::finish);
            let mut index = start.expect("the start of the index should be written");
            index.extend(run(&texts, None).0.documents.into_values().flatten());
            let mut graph = SymbolGraph::default();
            let mut overlay = graph.scip_overlay("shop");
            overlay
                .add(
                    "index.scip",
                    ScipEncoding::Protobuf,
                    std::io::Cursor::new(&*index),
                    ScipResourceBudgets::unbounded(),
                )
                .expect("the index should load");
            overlay.finish();
            Self {
                files: files.to_vec(),
                graph,
            }
        }

        /// Where the last `name` in `code` leads: `cart.blood:4`, `unsettled`, or `nowhere`.
        fn target(&self, code: &str, name: &str) -> String {
            let mut places = self.files.iter().flat_map(|(path, source)| {
                let lines = (1..).zip(source.lines());
                lines.filter_map(move |(line, text)| {
                    let column = text.find(code)? + code.rfind(name)? + 1;
                    Some((*path, line, column))
                })
            });
            let place = places.next().expect("the code should be in the fixture");
            assert_eq!(places.next(), None, "`{code}` should be in one place");
            let (path, line, column) = place;
            let occurrences = self.graph.precise_occurrences_for_file("shop", path);
            let mut found = occurrences.iter().filter(|found| {
                (found.range.start_line, found.range.start_column) == (line, column)
            });
            let Some(occurrence) = found.next() else {
                return "nowhere".to_owned();
            };
            assert_eq!(found.next(), None, "a name has one meaning");
            if occurrence.symbol == Blood.open_symbol(name) {
                return "unsettled".to_owned();
            }
            if occurrence.symbol == outside_symbol(name) {
                return "outside".to_owned();
            }
            let definition = self
                .graph
                .precise_definition_occurrence_for_symbol("shop", &occurrence.symbol)
                .expect("a referenced declaration should be in the index");
            format!("{}:{}", definition.path, definition.range.start_line)
        }
    }

    // `blood check` accepts the fixture, and its language server gives the same definitions. It
    // differs only for `by` in `.Paid { by }`, which names a field and a local: it gives the local.
    #[test]
    fn names_lead_to_the_declarations_that_the_compiler_finds() {
        let files = [("cart.blood", CART), ("main.blood", MAIN)];
        let index = Indexed::new(&files);
        for (code, name, expected) in [
            // Paths, and the types that they go through.
            ("impl Priced for Item", "Priced", "cart.blood:8"),
            ("list.push(cart.Item.new", "Item", "cart.blood:4"),
            ("list.push(cart.Item.new", "new", "cart.blood:12"),
            ("ticks() + basket", "ticks", "main.blood:34"),
            // `Vec.new()` gets its element type from `push`.
            ("sum += item.total()", "total", "cart.blood:8"),
            ("+ item.count() }", "count", "cart.blood:13"),
            ("item => item.count()", "count", "cart.blood:13"),
            ("list[0].tags", "tags", "cart.blood:4"),
            // `is` binds a name in the condition and after it.
            ("&& found.price", "price", "cart.blood:4"),
            ("return found.total()", "total", "cart.blood:8"),
            // Patterns take their variants and fields from the matched value.
            (".Open => basket", "Open", "cart.blood:6"),
            (".Paid { by } =>", "by", "cart.blood:6"),
            (".Failed(item) => item.price", "price", "cart.blood:4"),
            ("patterns(.Open", "Open", "cart.blood:6"),
            ("cart.LIMIT =>", "LIMIT", "cart.blood:3"),
            // An operation is called through its service.
            ("{ Clock.now() +", "now", "main.blood:3"),
            ("+ helper() }", "helper", "main.blood:13"),
            ("ticks() + basket.count", "count", "cart.blood:5"),
            // Here `helper` is a local with the name of a function.
            ("tags.len() + helper", "helper", "nowhere"),
        ] {
            assert_eq!(index.target(code, name), expected, "`{name}` in `{code}`");
        }
        let symbols = index
            .graph
            .precise_occurrences_for_file("shop", "main.blood");
        let mut symbols = symbols.iter().map(|occurrence| &occurrence.symbol);
        assert!(!symbols.any(|symbol| symbol.starts_with(OPEN_PREFIX)));
    }

    #[test]
    fn implementations_are_linked_to_what_they_implement() {
        let files = [("cart.blood", CART), ("main.blood", MAIN)];
        let index = Indexed::new(&files);
        let implementations = |symbol: &str| {
            let kinds = [crate::graph::PreciseRelationshipKind::Implementation];
            let graph = &index.graph;
            graph
                .precise_relationships_to_symbol_by_kinds("shop", symbol, &kinds)
                .into_iter()
                .map(|relationship| relationship.from_symbol)
                .collect::<Vec<_>>()
        };
        assert_eq!(
            implementations("frigg blood . . shop/cart/Priced#total()."),
            [
                "frigg blood . . `cart.blood`/`impl Priced for Cart`#total().",
                "frigg blood . . `cart.blood`/`impl Priced for Item`#total().",
            ]
        );
        assert_eq!(
            implementations("frigg blood . . shop/Clock#"),
            ["frigg blood . . shop/Fixed#"]
        );
        assert_eq!(
            implementations("frigg blood . . shop/Clock#now()."),
            ["frigg blood . . shop/Fixed#now(layer)."]
        );
    }

    #[test]
    fn names_stay_unsettled_when_the_source_does_not_tell() {
        let broken = "namespace shop
fn broken() { let item = cart.Item.new(4); let ) = (; item.count() }
fn after() -> u64 { cart.Item.new(4).count() }
fn unknown(item: image.Picture) -> u64 { item.count() }
fn outside(item: image.Item) -> image.Item { item }
fn found() -> cart.Item { cart.Item.new(4) }
fn limit() -> cart.Item { found() }
fn untyped(limit) -> u64 { limit.price }
fn unfinished(price: u64) {
    let found = cart.Item.new(price
    found.count()
}
fn rebound(state: cart.Item) {
    let state = load(state
    state.count()
}
fn half(count: u64) {
    let limit = count as
    limit.half
    let found:
    found.half
}
";
        let open = "test \"starts with an open name\" { image.load(2).count() }\n";
        let files = [
            ("cart.blood", CART),
            ("broken.blood", broken),
            ("open.blood", open),
        ];
        let index = Indexed::new(&files);
        assert_eq!(index.target("load(2).count()", "count"), "unsettled");
        // Otherwise navigation takes the nearest name for the open one.
        assert!(index.graph.is_file_of_own_index("shop", "open.blood"));
        // A syntax error costs neither the other declarations nor the other file.
        assert_eq!(index.target("new(4).count()", "count"), "cart.blood:13");
        assert_eq!(index.target("for item in c.items", "items"), "cart.blood:5");
        assert_eq!(
            index.target("let item = cart.Item.new", "new"),
            "cart.blood:12"
        );
        // The parser loses the parameter `limit`, which is not the function.
        assert_eq!(index.target("{ limit.price", "limit"), "unsettled");
        // Without its `)` the value goes on, but `found` and the second `state` are already new.
        assert_eq!(index.target("found.count()", "found"), "nowhere");
        assert_eq!(index.target("found.count()", "count"), "unsettled");
        assert_eq!(index.target("state.count()", "count"), "unsettled");
        // A type is expected here, and `limit` and `found` are also functions.
        assert_eq!(index.target("limit.half", "limit"), "unsettled");
        assert_eq!(index.target("found.half", "found"), "unsettled");
        // `image` is a package outside the project, so this `Item` is not the one in `cart`.
        assert_eq!(index.target("{ item.count() }", "count"), "unsettled");
        assert_eq!(index.target("-> image.Item", "Item"), "outside");
    }

    // `blood check` accepts these files too, and its language server gives the same definitions. It
    // gives none for names in strings.
    #[test]
    fn names_are_looked_up_in_the_order_of_the_compiler() {
        let cart = "namespace app.r#type

pub const LIMIT: u8 = 3
pub struct Broken { code: u64 }
pub struct Cart { items: u64 = 0 }

pub trait Counted { fn weight(c: Self) -> u64 }
impl Counted for Cart { fn weight(c: Cart) -> u64 { c.items } }

priv fn Cart.weigh(c: Cart) -> u64 { c.items }
pub fn Cart.size(c: Cart) -> u64 { helper(c) + c.weigh() }
pub fn Cart.total(c: Cart) -> u64 { size(c) }
fn helper(c: Cart) -> u64 { c.items }
fn load(n: u64) -> u64 fails { Broken } { if n > 1 { fail Broken { code: 1 } }; n }
pub fn label() -> str { \"at most $LIMIT or ${LIMIT}\" }
pub fn caught() -> u64 { load(1) catch { Broken => 2 } }
";
        let main = "fn size(n: u64) -> u64 { n }
fn helper(n: u64) -> u64 { n + size(n) }

namespace app

pub trait Weighed { fn weigh(c: Self) -> u64 }
impl Weighed for app.r#type.Cart { fn weigh(c: app.r#type.Cart) -> u64 { c.total() } }

fn main() {
    let cart = r#type.Cart { items: 2 }
    let _ = cart.weigh() + cart.weight() + helper(1)
    let _ = r#type.label()
    let _ = r#type.caught()
}
";
        let files = [("cart.blood", cart), ("main.blood", main)];
        let index = Indexed::new(&files);
        for (code, name, expected) in [
            // The namespace comes before the functions without one.
            ("{ helper(c) +", "helper", "cart.blood:13"),
            ("+ helper(1)", "helper", "main.blood:2"),
            // Inside `Cart.total`, `size` can be `Cart.size`.
            ("{ size(c) }", "size", "cart.blood:11"),
            ("n + size(n)", "size", "main.blood:1"),
            // A private method hides one of a trait, but only in its own file.
            ("+ c.weigh()", "weigh", "cart.blood:10"),
            ("cart.weigh() +", "weigh", "main.blood:6"),
            ("r#type.label()", "label", "cart.blood:15"),
            // A capitalized name in a pattern is something to compare with.
            ("catch { Broken =>", "Broken", "cart.blood:4"),
            ("at most $LIMIT", "LIMIT", "cart.blood:3"),
            ("or ${LIMIT}", "LIMIT", "cart.blood:3"),
        ] {
            assert_eq!(index.target(code, name), expected, "`{name}` in `{code}`");
        }
    }

    #[test]
    fn names_from_outside_are_those_that_the_project_cannot_declare() {
        // Like in the repository of Blood itself, a derive makes `Wire_for_Line`.
        let codec = "namespace shop.codec\n\npub trait Wire { }\npub struct Tag { }\n";
        let main = "namespace shop

fn main(n: u64, tag: image.Tag) {
    let _ = codec.Wire_for_Line(n)
    let _ = shop.codec.Wire_for_Tag(n)
    let _ = u64.MAX + u64.wrapping_add(n, 1)
    let _ = str.len(\"a\")
}
";
        let standard = "namespace std.u64\npub const MAX: u64 = 9\n\nnamespace std.text\npub fn len(s: str) -> u64 { 0 }\n";
        // The name of this struct is too long for the index.
        let long = format!("namespace {}\nstruct Tag {{ }}\n", "n".repeat(300));
        let places = [
            ("image.Tag", "Tag"),
            ("codec.Wire_for_Line", "Wire_for_Line"),
            ("shop.codec.Wire_for_Tag", "codec"),
            ("u64.MAX", "MAX"),
            ("u64.wrapping_add", "wrapping_add"),
            ("str.len", "len"),
        ];
        let targets = |third: (&'static str, &'static str)| {
            let index = Indexed::new(&[("codec.blood", codec), ("main.blood", main), third]);
            places.map(|(code, name)| index.target(code, name))
        };
        let (out, open) = ("outside", "unsettled");
        assert_eq!(
            targets(("other.blood", "")),
            [out, open, open, out, out, out]
        );
        let (max, len) = ("std.blood:2", "std.blood:5");
        assert_eq!(
            targets(("std.blood", standard)),
            [out, open, open, max, out, len]
        );
        let long = &*long.leak();
        assert_eq!(
            targets(("long.blood", long)),
            [open, open, open, out, out, out]
        );

        // The same comes out if the other file is new, although `main.blood` did not change.
        let main = ("main.blood", Some(main));
        let (alone, _) = run(&[main], None);
        for other in ["namespace shop.codec\nfn load() { }\n", standard, long] {
            let files = [main, ("other.blood", Some(other))];
            let (expected, _) = run(&files, None);
            assert!(expected.documents["main.blood"] != alone.documents["main.blood"]);
            assert!(run(&files, Some(&alone)).0 == expected, "{other}");
        }
    }

    // `blood check` accepts these files too. Its language server gives the same definitions, and none
    // for a member of a value that comes out of a `match` or another string.
    #[test]
    fn a_string_with_a_tag_has_the_type_that_its_tag_gives() {
        let markup = "namespace markup

pub struct Text { raw: str }
pub struct Bad { at: u64 }
pub struct Builder { raw: str }

@interpolator
pub fn begin(_holes: u64, _bytes: u64) -> Builder { Builder { raw: \"\" } }
pub fn Builder.lit(mut b: Builder, chunk: str) { b.raw.push(chunk) }
pub fn Builder.val(mut b: Builder, value: str) { b.raw.push(value) }
pub fn Builder.finish(move b: Builder) -> Text fails { Bad } {
    if b.raw.len() > 9 { fail Bad { at: 9 } }
    Text { raw: b.raw.clone() }
}
pub fn Text.is_empty(t: Text) -> bool { t.raw.is_empty() }
";
        let main = "fn name() -> str { \"x\" }
fn load(n: u64) -> u64 fails { markup.Bad } { if n > 1 { fail markup.Bad { at: n } }; n }

fn pick(n: u64) -> bool fails { markup.Bad } {
    let text = match n { 0 => markup\"a\"?, _ => markup\"b${markup\"${name()}\"?.raw}\"? }
    let code = { load(1)? } catch { markup.Bad { at } => at }
    let sum = 1 + load(2)? catch { markup.Bad { at } => at + n }
    text.is_empty() && markup\"c\"?.is_empty() && code == sum
}

test \"reads $name and ${...} as text\" { assert pick(0)? }
";
        let files = [("markup.blood", markup), ("main.blood", main)];
        let index = Indexed::new(&files);
        for (code, name, expected) in [
            ("=> markup\"a", "markup", "markup.blood:8"),
            ("_ => markup\"b", "markup", "markup.blood:8"),
            ("${name()}", "name", "main.blood:1"),
            ("\"?.raw", "raw", "markup.blood:3"),
            ("text.is_empty()", "is_empty", "markup.blood:15"),
            ("\"c\"?.is_empty()", "is_empty", "markup.blood:15"),
            // The value of `catch` is the block, and the sum.
            ("{ load(1)", "load", "main.blood:2"),
            ("catch { markup.Bad { at } => at }", "Bad", "markup.blood:4"),
            (
                "catch { markup.Bad { at } => at + n",
                "Bad",
                "markup.blood:4",
            ),
        ] {
            assert_eq!(index.target(code, name), expected, "`{name}` in `{code}`");
        }
    }

    #[test]
    fn a_type_parameter_belongs_to_its_own_declaration() {
        let source = "namespace shop
pub struct Line { price: u64 }
pub fn Line.total(l: Line) -> u64 { l.price }
pub trait Priced { fn total(p: Self) -> u64 }
pub enum Slot<T> { Empty, Full(T) }
fn own<T: Priced>(own: T) -> u64 { own.total() }
fn known<T: Priced>(other: T) -> u64 {
    let known = Slot<Line>.Empty
    if known is .Full(a) { a.total() } else { 0 }
}
fn unknown<T: Priced>(other: T) -> u64 {
    let unknown = Slot.Empty
    if unknown is .Full(b) { b.total() } else { 0 }
}
";
        let index = Indexed::new(&[("main.blood", source)]);
        assert_eq!(index.target("own.total()", "total"), "main.blood:4");
        assert_eq!(index.target("a.total()", "total"), "main.blood:3");
        assert_eq!(index.target("b.total()", "total"), "unsettled");
    }

    #[test]
    fn attributes_are_words_of_the_compiler_or_traits() {
        let source = "namespace shop
trait Wire { }
fn inline() { }
fn always() { }
fn plan() { }
@inline(always) fn one() { }
@derive(Wire) struct Line { @Wire(plan: plan) price: u64 }
@deriver(plan) trait Other { }
fn note() -> str { \"\"\"after $LIMIT, not \\$LIMIT\"\"\" }
const LIMIT: u8 = 3
";
        let index = Indexed::new(&[("main.blood", source)]);
        assert_eq!(index.target("@inline(", "inline"), "nowhere");
        assert_eq!(index.target("@inline(always", "always"), "nowhere");
        assert_eq!(index.target("@derive(Wire", "Wire"), "main.blood:2");
        assert_eq!(index.target("{ @Wire", "Wire"), "main.blood:2");
        assert_eq!(index.target("(plan: plan", "plan"), "main.blood:5");
        assert_eq!(index.target("@deriver(plan", "plan"), "main.blood:5");
        // The parser gives such a string as one piece.
        assert_eq!(index.target("after $LIMIT", "LIMIT"), "main.blood:10");
        assert_eq!(index.target("not \\$LIMIT", "LIMIT"), "nowhere");
    }

    #[test]
    fn a_declaration_next_to_a_syntax_error_is_not_a_use() {
        // The grammar does not know that a string with a prefix can follow `=>`.
        let source = "namespace shop
fn all(filter: Filter) -> u8 {
    match filter { .Open => sql\"a, b\", }
}
fn one(id: i64) -> u8 { 1 }
";
        let files = [("main.blood", source)];
        let index = Indexed::new(&files);
        assert_eq!(index.target("fn one(", "one"), "main.blood:5");
    }

    #[test]
    fn programs_that_repeat_a_name_use_their_own_declaration() {
        let one = "namespace app
fn main() { run() }
fn run() { }
";
        let two = "namespace app
fn run() { }
pub fn start() { run() }
";
        let three = "fn run() { }
namespace app
fn other() { run(); start() }
";
        let files = [
            (
                "one/package.blood",
                "Package {\n    name: \"one\"\n    entry: \"app.main\"\n    deps: [Dep { name: \"two\" }]\n}\n",
            ),
            ("one/main.blood", one),
            (
                "two/package.blood",
                "Package { name: \"two\", entry: \"app.start\" }\n",
            ),
            ("two/main.blood", two),
            ("three.blood", three),
            (
                "four/package.blood",
                "Package { name: \"four\", entry: \"app.run }\n",
            ),
            (
                "five/package.blood",
                "Package { name: \"five\", src: \"src\", entry: \"shop.open\" }\n",
            ),
            ("five/src/main.blood", "namespace shop\nfn open() { }\n"),
            ("five/bench/main.blood", "namespace shop\nfn open() { }\n"),
        ];
        let index = Indexed::new(&files);
        assert_eq!(index.target("main() { run()", "run"), "one/main.blood:3");
        assert_eq!(index.target("start() { run()", "run"), "two/main.blood:2");
        // Outside both packages either one could be meant, and certainly not the `run` without a
        // namespace.
        assert_eq!(index.target("other() { run()", "run"), "unsettled");
        assert_eq!(index.target("; start()", "start"), "two/main.blood:3");

        // A manifest names the function that the package starts with, and nothing else.
        assert_eq!(index.target("\"app.main", "main"), "one/main.blood:2");
        assert_eq!(index.target("\"app.start", "start"), "two/main.blood:3");
        assert_eq!(index.target("\"shop.open", "open"), "five/src/main.blood:2");
        for (code, name) in [
            ("Dep {", "Dep"),
            ("deps: [Dep", "deps"),
            ("\"one\"", "one"),
            // This manifest has a syntax error.
            ("\"app.run }", "run"),
        ] {
            assert_eq!(index.target(code, name), "nowhere");
        }
    }

    #[test]
    fn sources_that_nest_without_end_cost_only_their_own_names() {
        let wide = "Alias0<(T, T, T, T, T, T, T, T, T, T, T, T, T, T, T, T, T, T, T, T)>";
        let mut source = "namespace shop
type Round = Trip
type Trip = Tour
type Tour = Round
type Growing<T> = Growing<Vec<T>>
fn total() -> u64 { 1 }
fn round(a: Round) -> u64 { a.total() }
fn growing(b: Growing<u8>) -> u64 { b.total() }
fn wide(c: Alias9<u8>) -> u64 { for d in c { d.total() }; 1 }
fn after() -> u64 { total() }
type Alias0<T> = Vec<[T]>
"
        .to_owned();
        for number in 1..10 {
            let next = wide.replace("Alias0", &format!("Alias{}", number - 1));
            source.push_str(&format!("type Alias{number}<T> = {next}\n"));
        }
        let path = ".a".repeat(50_000);
        source.push_str(&format!("fn long() {{ source{path} }}\n"));
        source.push_str(&format!(
            "@source{path}\n@derive(source{path})\nstruct S {{ }}\n"
        ));
        let deep = "Vec<".repeat(5_000) + "u8" + &">".repeat(5_000);
        source.push_str(&format!("fn deep(e: {deep}) {{ }}\n"));
        let conditions = "if ".repeat(100) + "true" + &" { true }".repeat(100);
        source.push_str(&format!("fn conditions() {{ {conditions} }}\n"));
        source.push_str("fn last() -> u64 { total() + 1 }\n");
        // The parser takes quadratic time for these, and is stopped.
        let endless = format!("fn endless() {{ {}total() }}\n", "return ".repeat(2_000));
        let files = [
            ("main.blood", &*source.leak()),
            ("endless.blood", &*endless.leak()),
        ];
        let index = Indexed::new(&files);
        for code in ["a.total()", "b.total()", "d.total()", "return total()"] {
            assert_eq!(index.target(code, "total"), "unsettled", "`{code}`");
        }
        for code in ["{ total() }", "{ total() +"] {
            assert_eq!(index.target(code, "total"), "main.blood:6", "`{code}`");
        }
    }

    #[test]
    fn a_file_with_too_many_declarations_is_like_one_that_nobody_can_read() {
        let main = "fn main(e: E) { helper() e.f() start() }\nfn helper() { }\n";
        let resolved = |variants: usize| {
            let large = format!("fn start() {{ }}\nenum E {{ {} }}\n", "A,".repeat(variants));
            let files = [("large.blood", Some(&*large)), ("main.blood", Some(main))];
            let (first, summary) = run(&files, None);
            assert_eq!(run(&files, Some(&first)).0, first);
            (
                first.documents.keys().cloned().collect(),
                summary.unfinished,
            )
        };
        let both = ["large.blood", "main.blood"].map(str::to_owned);
        // The function and the enum count too.
        assert_eq!(resolved(MAX_DECLARATIONS - 2), (both.to_vec(), 0));
        assert_eq!(resolved(MAX_DECLARATIONS - 1), (both[1..].to_vec(), 1));

        let large = format!(
            "fn start() {{ }}\nstruct S {{ {} }}\n",
            "a:E,".repeat(MAX_DECLARATIONS)
        );
        let index = Indexed::new(&[("large.blood", large.leak()), ("main.blood", main)]);
        assert_eq!(index.target("{ helper()", "helper"), "main.blood:2");
        assert_eq!(index.target("e.f() start()", "start"), "unsettled");
    }

    #[test]
    fn a_type_with_thousands_of_traits_costs_only_the_names_after_it() {
        let mut traits = "struct S { }\nfn helper() { }\n".to_owned();
        for number in 0..3_000 {
            traits.push_str(&format!("trait T{number} {{ fn f{number}(s: Self) }}\n"));
            traits.push_str(&format!(
                "impl T{number} for S {{ fn f{number}(s: S) {{ }} }}\n"
            ));
        }
        let files = [
            ("traits.blood", &*traits.leak()),
            (
                "main.blood",
                "fn main(s: S) {\n    helper()\n    s.f7()\n    let _ = helper()\n}\n",
            ),
        ];
        let index = Indexed::new(&files);
        assert_eq!(index.target("    helper()", "helper"), "traits.blood:2");
        assert_eq!(index.target("s.f7()", "f7"), "unsettled");
        assert_eq!(index.target("_ = helper()", "helper"), "unsettled");
    }

    /// Types that nest deeper than the state can hold are still read.
    fn with_deep_type(text: &str) -> String {
        let deep = "Vec<".repeat(45) + "u8" + &">".repeat(45);
        format!("{text}fn deep(a: {deep}) {{ }}\n")
    }

    #[test]
    fn a_run_resolves_only_what_can_have_changed() {
        let [user, helper] = ["fn main() { helper() }\n", "fn helper() { }\n"].map(with_deep_type);
        let files = [("a.blood", Some(&*user)), ("lib/b.blood", Some(&*helper))];
        let (first, summary) = run(&files, None);
        assert_eq!((summary.files, summary.read, summary.resolved), (2, 2, 2));

        let (again, summary) = run(&files, Some(&first));
        assert!(summary.is_unchanged && again == first);

        // The function has moved, which only its own file shows.
        let moved = format!("\n{helper}");
        let moved = [files[0], ("lib/b.blood", Some(&*moved))];
        let (after, summary) = run(&moved, Some(&first));
        assert!(!summary.is_unchanged);
        assert_eq!((summary.files, summary.read, summary.resolved), (2, 1, 1));
        assert!(after == run(&moved, None).0);

        // The texts are the same, but `helper` is in another package.
        let packages = [files[0], files[1], ("lib/package.blood", Some(""))];
        let (package, _) = run(&packages, Some(&first));
        assert!(package.documents != first.documents);
        assert!(package == run(&packages, None).0);

        let gone = &files[..1];
        assert!(run(gone, Some(&first)).0 == run(gone, None).0);
        assert_eq!(run(&[], Some(&first)).1.files, 0);
        assert!(!run(&[], None).1.is_unchanged, "there is no index yet");
    }

    #[test]
    fn a_file_that_changes_during_a_run_is_read_again() {
        let text = "fn one() { }\nfn two() { one() }\n";
        let texts = BTreeMap::from([("main.blood", Some(text))]);
        let expected = run_with(&texts, &|_| Some(text.to_owned()), None).0;
        for after_edit in [Some(format!("\n{text}")), None] {
            let times_read = std::sync::atomic::AtomicUsize::new(0);
            let read = |_: &str| match times_read.fetch_add(1, std::sync::atomic::Ordering::SeqCst)
            {
                0 => Some(text.to_owned()),
                _ => after_edit.clone(),
            };
            let (during, _) = run_with(&texts, &read, None);
            assert!(during.documents.is_empty(), "the places would be wrong");
            // The edit was undone.
            let (after, summary) = run_with(&texts, &|_| Some(text.to_owned()), Some(&during));
            assert_eq!(summary.read, 1);
            assert!(after == expected);
        }
    }

    #[test]
    fn files_of_one_size_and_time_can_change_places() {
        let (one, two) = ("\nfn one() { }\n", "fn two() { }\n\n");
        let main = ("main.blood", Some("fn main() { one(); two() }\n"));
        let before = [("a.blood", Some(one)), ("b.blood", Some(two)), main];
        let after = [("a.blood", Some(two)), ("b.blood", Some(one)), main];
        let (first, _) = run(&before, None);
        let (next, _) = run(&after, Some(&first));
        assert!(next.documents != first.documents);
        assert!(next == run(&after, None).0);
    }

    #[test]
    fn a_file_that_cannot_be_read_keeps_no_outdated_names() {
        let root = ("root.blood", Some("fn helper() { }\n"));
        let user = (
            "user.blood",
            Some("namespace shop\nfn main() { helper() }\n"),
        );
        let (first, _) = run(&[root, user], None);
        // Now `helper` means another function.
        let shop = ("shop.blood", Some("namespace shop\nfn helper() { }\n"));
        let files = [root, shop, ("user.blood", None)];
        assert!(run(&files, Some(&first)).0 == run(&files, None).0);
    }

    #[test]
    fn a_file_that_cannot_be_read_could_declare_every_other_name() {
        let main = "fn main(e: image.Error) { helper() }\n";
        let main = ("main.blood", Some(main));
        let helper = ("helper.blood", Some("fn helper() { }\n"));
        let [alone, both] = [&[main][..], &[main, helper]].map(|files| run(files, None).0);
        let files = [main, ("helper.blood", None)];
        let (unread, summary) = run(&files, None);
        assert_eq!((summary.files, summary.unfinished), (2, 1));
        for name in ["helper", "Error"] {
            let is_open = |run: &Run| {
                let open = Blood.open_symbol(name);
                let mut places = run.documents["main.blood"].windows(open.len());
                places.any(|place| place == open.as_bytes())
            };
            let open = [&alone, &both, &unread].map(is_open);
            assert_eq!(open, [false, false, true], "{name}");
        }

        for earlier in [&alone, &both] {
            assert!(run(&files, Some(earlier)).0 == unread);
        }
        assert!(run(&[main], Some(&unread)).0 == alone);
        assert!(run(&[main, helper], Some(&unread)).0 == both);
    }

    /// Replaces the lines of a state and seals it again, as somebody could who knows how.
    fn forged(run: &Run, change: impl FnOnce(&mut Vec<String>)) -> Run {
        let (state, _) = run.state.split_at(run.state.len() - blake3::OUT_LEN);
        let state = std::str::from_utf8(state).expect("a state is text");
        let mut lines = state.lines().map(str::to_owned).collect();
        change(&mut lines);
        let mut state = StateWriter(Vec::new());
        lines.iter().for_each(|line| state.add_declarations(line));
        Run {
            state: state.finish(),
            ..run.clone()
        }
    }

    #[test]
    fn a_damaged_or_forged_state_does_no_harm() {
        let main = "struct Line { }\nimpl Eq for Line { fn eq(a: Line) { } }\n";
        let files = [
            ("a.blood", Some("fn a() { }\n")),
            ("main.blood", Some(main)),
        ];
        let (expected, all) = run(&files, None);
        assert_eq!(all.read, 2);
        let mut damaged = expected.clone();
        damaged.state[20] ^= 1;
        let odd = forged(&expected, |lines| drop(lines.pop()));
        let short = Run {
            state: vec![0; 7],
            ..expected.clone()
        };
        for state in [damaged, odd, short] {
            let (after, summary) = run(&files, Some(&state));
            assert_eq!(summary, all);
            assert!(after == expected);
        }

        // An edit leads to a use of the rest of the state.
        let edited = [("a.blood", Some("\nfn a() { }\n")), files[1]];
        let expected_after = run(&edited, None).0;
        for (written, wrong) in [
            // The number of an item, and a function that is not there.
            (r#"{"Name":["Line",[]]}"#, r#"{"Item":[999999,[]]}"#),
            (
                r#""functions":{"start":1,"end":2}"#,
                r#""functions":{"start":1,"end":9}"#,
            ),
        ] {
            let forged = forged(&expected, |lines| {
                assert!(lines[2].contains(written), "{}", lines[2]);
                lines[2] = lines[2].replace(written, wrong);
            });
            assert!(run(&edited, Some(&forged)).0 == expected_after, "{wrong}");
        }

        // Nobody reads a state that is much larger than the files.
        let large = forged(&expected, |lines| {
            lines[0] = format!("[{}]", " ".repeat(1 << 18))
        });
        assert_eq!(run(&files, Some(&large)).1, all);
    }

    #[test]
    fn long_names_around_short_ones_do_not_fill_the_disk() {
        let namespace = format!("namespace {}\n", "n".repeat(250));
        let variants = format!("{namespace}enum E {{ {} }}\n", "A, ".repeat(5_000));
        let uses = format!("{namespace}fn f() {{ [{}] }}\n", "f, ".repeat(5_000));
        let files = [
            ("variants.blood", Some(&*variants)),
            ("uses.blood", Some(&*uses)),
            (
                "main.blood",
                Some("fn main() { helper() }\nfn helper() { }\n"),
            ),
        ];
        let (run, summary) = run(&files, None);
        assert_eq!(summary.unfinished, 2);
        // Each name takes 270 bytes or more, which made 4 MB of these 30 KB.
        let index = run
            .documents
            .values()
            .flatten()
            .copied()
            .collect::<Vec<_>>();
        assert!(index.len() < 2_000, "{}", index.len());
        assert_eq!(
            String::from_utf8_lossy(&index).matches("helper().").count(),
            3
        );
    }

    #[test]
    fn functions_share_the_type_parameters_around_them() {
        let bounds = ["Eq"; 500].join(" + ");
        let functions = (0..500).map(|number| format!("fn f{number}(a: T)\n"));
        let functions = functions.collect::<String>();
        let source = format!("trait Wide<T: {bounds}> {{\n{functions}}}\n");
        let (run, _) = run(&[("main.blood", Some(&source))], None);
        // Each function had its own list, which made 7 MB of these 12 KB.
        assert!(run.state.len() < 40 * source.len(), "{}", run.state.len());
    }

    #[test]
    fn the_grammar_reads_every_declaration_of_the_standard_library() {
        let sources = standard_library_sources(STANDARD_LIBRARY);
        for line in sources.iter().flat_map(|source| source.lines()) {
            let has_error = parse(line, |_, root| root.has_error()).expect("the parser should run");
            assert!(!has_error, "{line}");
        }
    }
}
