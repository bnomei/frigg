//! Finds what the names in the PHP files of a repository refer to.
//!
//! [`Php`] is a [`Language`] for [`frigg_scip::update`]. It reads the files and every
//! `composer.json` of a repository, and nothing else. What PHP itself declares comes with the
//! crate, in `std/php.php`. `std/laravel.php` has the part of Laravel that says which class of a
//! project a value has. It counts for repositories that ask for Laravel and do not contain it.
//!
//! Types come from declarations, from comments in the notation of PHPDoc, PHPStan and Psalm, and
//! from the code in between: assignments, conditions, calls and what they return. A name whose
//! meaning depends on something else is open: a parent class of another package, a method that only
//! `__call` answers to, a value that nothing declares.
//!
//! Blade templates are read as the PHP code that they stand for. The names of templates and
//! components lead to the files and classes that Laravel finds for them, as far as the repository
//! says where it looks. The symbol of a template is that of its file.

mod blade;
mod body;
mod call;
mod composer;
mod definitions;
mod directives;
mod doc;
mod expr;
mod facts;
mod flow;
mod guess;
mod infer;
mod inherit;
mod laravel;
mod lower;
mod names;
mod out;
mod project;
mod shared;
mod syntax;
mod templates;
mod types;
mod view;

use std::borrow::Cow;

use frigg_scip::{Budget, Guess, Language, Role, Source, Symbols, View, Writer};

use crate::blade::{Template, broken_code, is_template};
use crate::body::{open_names, resolve_file};
use crate::composer::Manifest;
use crate::definitions::define;
use crate::directives::link_components;
use crate::facts::Facts;
use crate::lower::{Lowered, lower};
use crate::out::Out;
use crate::project::{Answer, Project, Question};
use crate::syntax::parse;
use crate::view::ProjectView;

/// PHP code of any version.
#[derive(Debug, Clone, Copy, Default)]
pub struct Php;

fn is_manifest(path: &str) -> bool {
    path == "composer.json" || path.ends_with("/composer.json")
}

/// What PHP and Laravel declare.
const LIBRARY: &[(&str, &str)] = &[
    ("php.php", include_str!("../std/php.php")),
    ("laravel.php", include_str!("../std/laravel.php")),
];

impl Language for Php {
    const NAME: &'static str = "php";
    const VERSION: u64 = 5;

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
        LIBRARY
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

    fn can_guess(&self, guess: &Guess<'_>) -> bool {
        guess::is_likely(guess)
    }

    /// In seven projects, about one in 410 of 256,564 such names that the project has too is wrong.
    /// PHPStan and nikic/php-parser confirm 233,757 of them, and 399 random others were read. It goes
    /// wrong where a value is said to be of a class from outside, but is an object of the project's
    /// own class below it. A variable that a template gets can be a property of a view component.
    fn is_sure_of_outside(&self, written: &str) -> bool {
        !written.starts_with('$')
    }

    fn declare(&self, path: &str, text: &str, budget: &Budget) -> Option<Facts> {
        if is_manifest(path) {
            return Some(Facts::Manifest(Manifest::read(path, text, budget)));
        }
        let template = is_template(path).then(|| Template::read(text));
        let text = template
            .as_ref()
            .map_or(text, |template| &template.code.text);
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
        let view = ProjectView::new(view, path);
        if !is_template(path) {
            let out = Out {
                writer: out,
                map: None,
            };
            return resolve_code(path, text, view, out);
        }
        let template = Template::read(text);
        let code = &template.code;
        let map = Some(&code.map);
        resolve_code(path, &code.text, view, Out { writer: out, map });
        link_components(view, text, &template, out);
        for place in &template.broken {
            let code = broken_code(text, place);
            let map = Some(&code.map);
            if let Some(tree) = parse(&code.text) {
                let mut out = Out { writer: out, map };
                let lowered = Lowered::default();
                open_names(
                    tree.root_node(),
                    &code.text,
                    &lowered,
                    view.budget,
                    &mut out,
                );
            }
        }
    }
}

fn resolve_code(path: &str, text: &str, view: ProjectView<'_, '_>, mut out: Out<'_, '_>) {
    let Some(tree) = parse(text) else {
        return;
    };
    let lowered = lower(path, &tree, text, view.budget);
    // Without the keys, nobody knows what the file declares.
    let Some(keys) = view.own_keys() else {
        return open_names(tree.root_node(), text, &lowered, view.budget, &mut out);
    };
    define(view, keys, &lowered, &mut out);
    resolve_file(view, keys, &tree, text, &lowered, out);
}
