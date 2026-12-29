//! Rust as a language of the frame that all resolvers share.

use std::borrow::Cow;

use frigg_scip::{Budget, Language, Out, Role, Source, Symbols, Writer, Written, stored};
use rustc_hash::FxHashMap;

use crate::ast::{FileItems, Intern, LocalNames};
use crate::cargo;
use crate::lower::read_items;
use crate::project::{FileId, Project, Unread};
use crate::resolve::resolve_file;
use crate::stable::{Ids, answers, key_of_file};
use crate::symbols::write_links;
use crate::syntax::parse_file;
use crate::tokens::Origin;
use crate::types::View;
use crate::work::Work;

const STANDARD_LIBRARY: &[(&str, &str)] = &[("std.rs", include_str!("../std/std.rs"))];

/// Finds what the names in the Rust files of a repository refer to.
pub struct Rust;

stored! {
    pub enum Facts {
        /// The text of a `Cargo.toml`. What it means depends on the others.
        Manifest(Box<str>),
        Code(FileItems),
    }

    /// The key of a question, see [`answers`].
    #[derive(Clone, Copy, PartialEq, Eq, Hash)]
    pub struct Question { key: u64 }
}

pub struct Known {
    project: Project,
    ids: Ids,
    /// Fingerprints of the answers to all questions.
    answers: FxHashMap<u64, u64>,
}

/// Lets a file look at the project. The file does so through a [`View`], which remembers what it
/// used, and in the end it asks for all of that.
#[derive(Clone, Copy)]
pub struct Answer<'p> {
    known: &'p Known,
    fingerprint: u64,
}

impl Written for Answer<'_> {
    fn write(&self, out: &mut Out) {
        self.fingerprint.write(out);
    }
}

impl Language for Rust {
    const NAME: &'static str = "rust";
    const VERSION: u64 = 13;

    type Facts = Facts;
    type Project = Known;
    type Question = Question;
    type Answer<'p> = Answer<'p>;

    fn role(&self, path: &str) -> Option<Role> {
        let name = path.rsplit('/').next()?;
        match name.rsplit_once('.')? {
            (_, "rs") => Some(Role::Source),
            _ if name == "Cargo.toml" => Some(Role::Manifest),
            _ => None,
        }
    }

    fn library(&self) -> &[(&str, &str)] {
        STANDARD_LIBRARY
    }

    fn open_name<'n>(&self, written: &'n str) -> Cow<'n, str> {
        Cow::Borrowed(written.strip_prefix("r#").unwrap_or(written))
    }

    /// rust-analyzer finds the declaration in the repository for 13 of 185,198 of these names in bat,
    /// ripgrep, tokio, ruff and Frigg, counting only names that something there has too.
    fn is_sure_of_outside(&self, _written: &str) -> bool {
        true
    }

    /// The parser has a limit of its own, and the rest takes one step for each node.
    fn declare(&self, path: &str, text: &str, _: &Budget) -> Option<Facts> {
        if self.role(path) == Some(Role::Manifest) {
            return Some(Facts::Manifest(text.into()));
        }
        let (tree, left_out) = parse_file(text)?;
        let mut items = read_items(tree.root_node(), text, &Origin::Offset(0));
        // Code that is left out can declare any name that is in it.
        for span in left_out {
            let name = &text[span.start as usize..span.end as usize];
            let name = items.names.intern(&self.open_name(name));
            items.mentioned.push(name);
        }
        Some(Facts::Code(items))
    }

    fn project(
        &self,
        sources: Vec<Source<Facts>>,
        symbols: &mut Symbols,
        budget: &Budget,
    ) -> Known {
        let mut manifests = FxHashMap::default();
        let mut code = Vec::new();
        let mut sources = sources.into_iter();
        let library = match sources.next().and_then(|library| library.facts) {
            Some(Facts::Code(items)) => items,
            _ => FileItems::default(),
        };
        // A module whose file is not known is like one without a file.
        let mut paths = Vec::new();
        let mut unread = Unread::default();
        for Source { path, facts } in sources {
            paths.push(path.clone());
            match facts {
                Some(Facts::Manifest(text)) => {
                    manifests.insert(path, text);
                }
                Some(Facts::Code(items)) => code.push((path, items)),
                None => {
                    unread.any = true;
                    unread.manifests |= self.role(&path) == Some(Role::Manifest);
                }
            }
        }

        let work = Work::for_project(budget);
        let workspace = cargo::read_workspace(&paths, |path| manifests.get(path), &work);
        let mut project = Project::new(workspace, library, code, unread, &work);
        let left = work.left();
        // Neither of them needs the other.
        let (steps, ids) = rayon::join(|| project.read_types(left), || Ids::new(&project, symbols));
        if !work.spend(steps) {
            project.give_up();
        }
        Known {
            answers: answers(&project, &ids),
            project,
            ids,
        }
    }

    fn answer<'p>(&self, known: &'p Known, question: &Question, _: &Budget) -> Option<Answer<'p>> {
        let fingerprint = *known.answers.get(&question.key)?;
        Some(Answer { known, fingerprint })
    }

    fn resolve(
        &self,
        path: &str,
        text: &str,
        asked: &frigg_scip::View<'_, Self>,
        out: &mut Writer<'_, Self>,
    ) {
        let ask = |key| asked.ask(Question { key });
        let Some(Answer { known, .. }) = ask(key_of_file(path)) else {
            return;
        };
        let Known { project, ids, .. } = known;
        let file = project
            .files
            .binary_search_by(|other| other.as_str().cmp(path));
        let Ok(file) = file else {
            return;
        };
        let work = match project.is_spent {
            true => Work::new(0),
            false => Work::for_file(project.files.len(), text.len()),
        };
        let view = View::new(project, work);
        let mut names = LocalNames::new(&project.names);
        let links = resolve_file(&view, &mut names, file as FileId, text);
        write_links(&view, ids, text, project.module_of_file[file], &links, out);
        for question in view.into_asked() {
            ask(ids.key(question, |name| names.text(name)));
        }
    }
}
