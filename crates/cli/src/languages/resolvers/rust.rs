//! The resolver for Rust, which has a frame of its own.

use std::io;

use frigg_scip::{Declaration, Document, Occurrence, Place, Role, Summary, SymbolKind};

use super::{ReadText, Resolver, TakeDocument, encode};

/// Resolving follows the nesting of the code. Only what is used of a stack takes memory.
const STACK_BYTES: usize = 32 << 20;

pub(super) struct Rust;

impl Resolver for Rust {
    fn name(&self) -> &'static str {
        "rust"
    }

    fn version(&self) -> u64 {
        frigg_scip_rust::version()
    }

    fn role_of(&self, path: &str) -> Option<Role> {
        let name = path.rsplit('/').next()?;
        match name.rsplit_once('.')? {
            (_, "rs") => Some(Role::Source),
            _ if name == "Cargo.toml" => Some(Role::Manifest),
            _ => None,
        }
    }

    fn open_symbol(&self, name: &str) -> String {
        frigg_scip_rust::open_symbol(name)
    }

    fn update(
        &self,
        threads: usize,
        files: &[frigg_scip::File],
        read: ReadText<'_>,
        earlier: Option<&[u8]>,
        take: TakeDocument<'_>,
    ) -> io::Result<(Vec<u8>, Summary)> {
        let files = files.iter().map(|file| frigg_scip_rust::File {
            path: file.path.clone(),
            signature: file.signature,
        });
        let files = files.collect::<Vec<_>>();
        let encode = |document| encode("rust", &shared(document));
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(threads)
            .stack_size(STACK_BYTES)
            .build()
            .map_err(io::Error::other)?;
        let update = || frigg_scip_rust::update(&files, read, earlier, encode, take);
        let (state, summary) = pool.install(update)?;
        let summary = Summary {
            files: summary.files,
            read: summary.read,
            resolved: summary.resolved,
            unfinished: 0,
            is_unchanged: false,
        };
        Ok((state, summary))
    }
}

/// The same document in the words of the shared crate.
fn shared(document: frigg_scip_rust::Document) -> Document {
    let occurrences = document.occurrences.iter().map(|occurrence| Occurrence {
        place: Place {
            start_line: occurrence.place.start_line,
            start_column: occurrence.place.start_column,
            end_line: occurrence.place.end_line,
            end_column: occurrence.place.end_column,
        },
        symbol: occurrence.symbol,
        is_definition: occurrence.is_definition,
    });
    let occurrences = occurrences.collect();
    let declarations = document.declarations.into_iter();
    let declarations = declarations.map(|declaration| Declaration {
        symbol: declaration.symbol,
        name: declaration.name,
        kind: kind(declaration.kind),
        implements: Vec::from_iter(declaration.implements),
        of_type: declaration.implemented_for,
    });
    Document {
        path: document.path,
        symbols: document.symbols,
        occurrences,
        declarations: declarations.collect(),
    }
}

fn kind(kind: frigg_scip_rust::SymbolKind) -> SymbolKind {
    use frigg_scip_rust::SymbolKind as Rust;
    match kind {
        Rust::Module => SymbolKind::Module,
        Rust::Struct => SymbolKind::Struct,
        Rust::Enum => SymbolKind::Enum,
        Rust::Variant => SymbolKind::EnumMember,
        Rust::Field => SymbolKind::Field,
        Rust::Trait => SymbolKind::Trait,
        Rust::Impl => SymbolKind::Impl,
        Rust::Function => SymbolKind::Function,
        Rust::Method => SymbolKind::Method,
        Rust::AssociatedFunction => SymbolKind::StaticMethod,
        Rust::Constant => SymbolKind::Constant,
        Rust::Static => SymbolKind::StaticVariable,
        Rust::TypeAlias => SymbolKind::TypeAlias,
        Rust::AssociatedType => SymbolKind::AssociatedType,
        Rust::Macro => SymbolKind::Macro,
        Rust::TypeParameter => SymbolKind::TypeParameter,
        Rust::Variable => SymbolKind::Variable,
    }
}
