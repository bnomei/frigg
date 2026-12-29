//! Finds what the names in TypeScript and TSX code refer to, without `tsc` and without anything
//! that is not in the repository.
//!
//! # Uses that are not found
//!
//! Nobody resolves JavaScript, components of Vue, Svelte and Astro, and templates of Angular. Names
//! that the project declares are left open in them, so a list of all uses says that it can have
//! gaps. It does not say so for these:
//!
//! - what a module exports by default, if nothing there names its file: `import.meta.glob("./*")`,
//!   `` import(`./${name}.ts`) ``, `all.money.default()`, imports that a tool such as Nuxt adds, and
//!   settings that call the module something else, such as `"exports": { "./a": "./src/b.ts" }`;
//! - what `import a = N.b` declares, if it is exported again;
//! - names with signs in them, such as `update:modelValue`, `item.name` and `1.5`, where they are
//!   not in quotes, and what `v-model` does with `modelValue`;
//! - names that a text writes in several parts or with `\`;
//! - templates that are no text at the place itself, such as `template: TEXT`, templates of Vue
//!   in JavaScript, and pages that no `templateUrl` names;
//! - files with other endings, such as `.md`, `.marko`, `.riot`, `.gts`, `.es6` and `.JS`.

mod calls;
mod checker;
mod config;
mod consumers;
mod facts;
mod gaps;
mod infer;
mod ir;
mod json;
mod lower;
mod members;
mod memo;
mod narrow;
mod project;
mod resolve;
mod syntax;
mod types;

use frigg_scip::{Budget, Language, Name, Role, Source, Symbols, View, Writer};

use crate::facts::Facts;
use crate::project::{Answer, Project, Question};

/// TypeScript and TSX.
#[derive(Debug, Clone, Copy, Default)]
pub struct TypeScript;

const LIBRARY: &[(&str, &str)] = &[
    ("standard.d.ts", include_str!("../library/standard.d.ts")),
    ("host.d.ts", include_str!("../library/host.d.ts")),
    ("react.d.ts", include_str!("../library/react.d.ts")),
];

impl Language for TypeScript {
    const NAME: &'static str = "typescript";
    const VERSION: u64 = 1;

    type Facts = Facts;
    type Project = Project;
    type Question = Question;
    type Answer<'p> = Answer<'p>;

    fn role(&self, path: &str) -> Option<Role> {
        if config::is_source(path) {
            Some(Role::Source)
        } else if consumers::is_consumer(path) {
            Some(Role::Consumer)
        } else {
            config::is_manifest(path).then_some(Role::Manifest)
        }
    }

    fn library(&self) -> &[(&str, &str)] {
        LIBRARY
    }

    /// scip-typescript finds the declaration in the repository for 26 of 90,836 of these names in
    /// nest, core, hono, excalidraw, zod, typeorm and query, counting only names that something
    /// there has too. Names of values that can hold anything stay open, such as what `json()` gives.
    fn is_sure_of_outside(&self, _written: &str) -> bool {
        true
    }

    fn declare(&self, path: &str, text: &str, budget: &Budget) -> Option<Facts> {
        if config::is_manifest(path) {
            return Some(Facts::Manifest(text.into()));
        }
        let Some(file) = lower::read_file(path, text) else {
            let words = syntax::words(text, 0..text.len()).into_iter();
            let words = words.map(|word| Name::of(&text[word]));
            let mut words = words.collect::<Vec<_>>();
            words.sort_unstable();
            words.dedup();
            return Some(Facts::Words(words));
        };
        Some(Facts::File(facts::prune(&file, budget).0))
    }

    fn project(
        &self,
        sources: Vec<Source<Facts>>,
        symbols: &mut Symbols,
        budget: &Budget,
    ) -> Project {
        Project::new(sources, LIBRARY.len(), symbols, budget)
    }

    fn answer<'p>(
        &self,
        project: &'p Project,
        question: &Question,
        budget: &Budget,
    ) -> Option<Answer<'p>> {
        project.answer(question, budget)
    }

    fn resolve(&self, path: &str, text: &str, view: &View<'_, Self>, out: &mut Writer<'_, Self>) {
        match self.role(path) {
            Some(Role::Consumer) => consumers::resolve(path, text, view, out),
            _ => resolve::resolve(path, text, view, out),
        }
    }
}
