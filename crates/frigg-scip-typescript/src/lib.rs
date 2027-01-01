//! Resolves TypeScript and TSX references from repository sources and bundled declarations,
//! without running `tsc`.
//!
//! An *open* reference records a possible project use without choosing a target.
//! An *outside* reference rules out a project target. An external call can still
//! return a project value, so its members need not be outside.
//!
//! # Consumer coverage limits
//!
//! The resolver scans JavaScript, JSX, Vue, Svelte, Astro, MDX and Angular HTML templates
//! for possible uses rather than resolving them. It marks the first match for each project
//! name as open, even in comments and strings. The scan can miss:
//!
//! - Default exports without a matching file name, including `import.meta.glob("./*")`,
//!   `` import(`./${name}.ts`) ``, `all.money.default()`, Nuxt auto-imports and remapped
//!   paths such as `"exports": { "./a": "./src/b.ts" }`.
//! - Re-exported `import a = N.b` aliases.
//! - Unquoted names with punctuation, such as `update:modelValue`, `item.name` and `1.5`,
//!   and implicit `modelValue` references from `v-model`.
//! - Names split across strings or written with escapes.
//! - Indirect templates such as `template: TEXT`, Vue templates in JavaScript, and HTML
//!   pages not referenced by `templateUrl`.
//! - Unsupported extensions such as `.md`, `.marko`, `.riot`, `.gts`, `.es6` and `.JS`.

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

/// Indexes `.ts`, `.tsx`, `.mts` and `.cts` files as one SCIP project.
/// Manifests guide resolution without producing documents. Non-TypeScript
/// consumers report possible uses but contribute no declarations.
#[derive(Debug, Clone, Copy, Default)]
pub struct TypeScript;

const LIBRARY: &[(&str, &str)] = &[
    ("standard.d.ts", include_str!("../library/standard.d.ts")),
    ("host.d.ts", include_str!("../library/host.d.ts")),
    ("react.d.ts", include_str!("../library/react.d.ts")),
];

impl Language for TypeScript {
    const NAME: &'static str = "typescript";
    const VERSION: u64 = 25;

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

    /// The graph requires a target-specific marker. A returned property may spell
    /// the callback differently, but a read of the property is still not a call.
    fn can_guess(&self, guess: &frigg_scip::Guess<'_>) -> bool {
        !guess.written.is_empty() && guess.after.trim_start().starts_with('(')
    }

    /// Outside links exclude uncertain values such as the result of `json()`, which stay open.
    fn is_sure_of_outside(&self, _written: &str) -> bool {
        true
    }

    fn declare(&self, path: &str, text: &str, budget: &Budget) -> Option<Facts> {
        if config::is_manifest(path) {
            return Some(Facts::Manifest(text.into()));
        }
        let Some(file) = lower::read_file(path, text) else {
            // Retain possible declarations by spelling. Without facts the project
            // would have to assume this file could declare any name.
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
