//! SCIP name resolution for PHP and Blade from repository sources and Composer manifests.
//!
//! Flow-sensitive inference uses native declarations and PHPDoc, PHPStan and Psalm
//! annotations. A reference can link to known declarations and still carry an open
//! name if a missing parent or dynamic dispatch could supply another project target.
//! Blade expressions map back to template spans; view references target the template file.
//!
//! `std/php.php` supplies built-ins. A dependency on `laravel/framework` or `illuminate/*`
//! enables `std/laravel.php` stubs, as does an unreadable `composer.json` (not invalid JSON).
//! Declaring Eloquent's base model in the project disables these stubs.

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
mod routes;
mod shared;
mod syntax;
mod templates;
mod translations;
mod types;
mod view;

pub use blade::blade_function_definitions;
pub use routes::route_definition_offsets;
pub use translations::{TranslationKey, translation_definition_offsets, translation_key_at};

use std::borrow::Cow;
use std::path::Path;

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

/// Indexes `.php` files, `artisan` and `composer.json` manifests with [`frigg_scip::update`].
#[derive(Debug, Clone, Copy, Default)]
pub struct Php;

/// Recognize Laravel's extensionless CLI entry point by filename alone (`artisan` at any depth).
pub fn is_artisan_path(path: &Path) -> bool {
    path.file_name().is_some_and(|name| name == "artisan")
}

fn is_manifest(path: &str) -> bool {
    path == "composer.json" || path.ends_with("/composer.json")
}

/// The order matches the reserved file IDs in `project`.
const LIBRARY: &[(&str, &str)] = &[
    ("php.php", include_str!("../std/php.php")),
    ("laravel.php", include_str!("../std/laravel.php")),
];

impl Language for Php {
    const NAME: &'static str = "php";
    const VERSION: u64 = 16;

    type Facts = Facts;
    type Project = Project;
    type Question = Question;
    type Answer<'p> = Answer<'p>;

    fn role(&self, path: &str) -> Option<Role> {
        if is_manifest(path) {
            return Some(Role::Manifest);
        }
        (path.ends_with(".php") || is_artisan_path(Path::new(path))).then_some(Role::Source)
    }

    fn library(&self) -> &[(&str, &str)] {
        LIBRARY
    }

    /// Open names lack a symbol kind, so normalize for case-insensitive class and method lookup.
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

    /// A Blade variable can refer to a view component property supplied by the project.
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
    // Without declaration keys, report open names rather than guessing targets.
    let Some(keys) = view.own_keys() else {
        return open_names(tree.root_node(), text, &lowered, view.budget, &mut out);
    };
    define(view, keys, &lowered, &mut out);
    resolve_file(view, keys, &tree, text, &lowered, out);
}
