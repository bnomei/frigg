//! Finds what the names in the PHP files of a repository refer to.
//!
//! [`Php`] is a [`Language`] for [`frigg_scip::update`]. It reads the files and every
//! `composer.json` of a repository, and nothing else. What PHP itself declares comes with the
//! crate, in `std/php.php`.
//!
//! Types come from declarations, from comments in the notation of PHPDoc, PHPStan and Psalm, and
//! from the code in between: assignments, conditions, calls and what they return. A name whose
//! meaning depends on something else is open: a parent class of another package, a method that only
//! `__call` answers to, a value that nothing declares.

mod body;
mod composer;
mod definitions;
mod doc;
mod expr;
mod facts;
mod flow;
mod infer;
mod lower;
mod names;
mod project;
mod syntax;
mod types;
mod view;

use std::borrow::Cow;

use frigg_scip::{Budget, Language, Role, Source, Symbols, View, Writer};

use crate::body::{open_names, resolve_file};
use crate::composer::Manifest;
use crate::definitions::define;
use crate::facts::Facts;
use crate::lower::lower;
use crate::project::{Answer, Project, Question};
use crate::syntax::parse;
use crate::view::ProjectView;

/// PHP code of any version.
#[derive(Debug, Clone, Copy, Default)]
pub struct Php;

fn is_manifest(path: &str) -> bool {
    path == "composer.json" || path.ends_with("/composer.json")
}

impl Language for Php {
    const NAME: &'static str = "php";
    const VERSION: u64 = 1;

    type Facts = Facts;
    type Project = Project;
    type Question = Question;
    type Answer<'p> = Answer<'p>;

    fn role(&self, path: &str) -> Option<Role> {
        if is_manifest(path) {
            return Some(Role::Manifest);
        }
        path.ends_with(".php").then_some(Role::Source)
    }

    fn library(&self) -> &[(&str, &str)] {
        &[("php.php", include_str!("../std/php.php"))]
    }

    /// PHP ignores the case of classes, functions and methods, and nothing tells here whether the
    /// name is one of them.
    fn open_name<'n>(&self, written: &'n str) -> Cow<'n, str> {
        let name = written.strip_prefix('$').unwrap_or(written);
        match name.bytes().any(|byte| byte.is_ascii_uppercase()) {
            true => Cow::Owned(name.to_ascii_lowercase()),
            false => Cow::Borrowed(name),
        }
    }

    fn declare(&self, path: &str, text: &str, budget: &Budget) -> Option<Facts> {
        if is_manifest(path) {
            return Some(Facts::Manifest(Manifest::read(path, text, budget)));
        }
        let tree = parse(text)?;
        Some(Facts::Code(lower(path, &tree, text, budget).code))
    }

    fn project(
        &self,
        sources: Vec<Source<Facts>>,
        symbols: &mut Symbols,
        budget: &Budget,
    ) -> Project {
        Project::new(sources, symbols, budget)
    }

    fn answer<'p>(
        &self,
        project: &'p Project,
        question: &Question,
        budget: &Budget,
    ) -> Option<Answer<'p>> {
        project.answer(*question, budget)
    }

    fn resolve(&self, path: &str, text: &str, view: &View<'_, Self>, out: &mut Writer<'_, Self>) {
        let Some(tree) = parse(text) else {
            return;
        };
        let lowered = lower(path, &tree, text, view.budget());
        let view = ProjectView::new(view, path);
        // Without the keys, nobody knows what the file declares.
        let Some(keys) = view.own_keys() else {
            return open_names(tree.root_node(), text, &lowered, view.budget, out);
        };
        define(view, keys, &lowered, out);
        resolve_file(view, keys, &tree, text, &lowered, out);
    }
}
