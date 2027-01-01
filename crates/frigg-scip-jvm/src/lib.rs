//! Resolves Java and Kotlin references against a shared project index.
//!
//! Both languages link to the source declaration. For example, Kotlin `bean.size` can
//! link to Java `getSize()`, and Java `UserKt.greet(user)` to a Kotlin `User.greet`
//! extension in `User.kt`. The caller's language determines overload selection.
//!
//! Source paths stand in for Gradle and Maven metadata. Main sources cannot see tests.
//! Cross-module visibility is approximate: duplicate fully qualified class names favor
//! nearby modules, with ties left open. Layouts such as `jvmMain/kotlin`, `common/src`
//! and `jvm/test` hide platform declarations from common code and other platforms.
//! `testData`, resources under `src` and templates with packages like `${package}`
//! have separate visibility.
//!
//! # Open and outside names
//!
//! Library and language-provided names, including implicit enum `values()`, count as outside.
//! Type propagation uses partial signatures for JDK 21, Kotlin stdlib 2.4 and coroutines
//! core 1.9, and selected Android, AndroidX and RikkaX APIs. The test libraries target
//! Kotlin test 2.3 and coroutines test 1.10.
//! Project packages, labels and implicit `it` and `field` produce no references.
//!
//! References stay open when a project target is possible but uncertain:
//!
//! - Unknown external types, lambda results and overloaded callable references can prevent
//!   overload selection. Kotlin lambda arity can distinguish overloads; `suspend` cannot.
//!   Context can affect type arguments, as in `f(List<A>)` versus `f(Object)` for a `List<B>`.
//! - Missing supertypes can hide inherited but not directly declared members. A possible JDK
//!   superclass method can take precedence over an interface redeclaration such as `size()`.
//! - Scala, Groovy and Lombok contribute possible names, not types. Lombok predictions exclude
//!   names copied by `@Delegate` or chosen by `lombok.config`.
//! - Protobuf messages and enums generated as separate Java classes can leave same-package names
//!   open, including Kotlin DSL properties on a matching `MessageKt.Dsl` or `message.copy { ... }`.
//! - Unimported project classes or functions, calls with `implies` contracts and parse errors
//!   can obscure targets. A Java identifier escape such as `\u0061` affects the entire file.
//!   A listed but unreadable file may declare any name in the packages implied by its path.
//!
//! # Limits
//!
//! - Package lookup checks at most 2,000 locations across modules before visibility filtering.
//!   Member and top-level function lookups cut off at 400 same-name candidates rather
//!   than choosing from a truncated list.
//! - Hierarchy traversal visits up to 200 classes before adding an implicit `Object`.
//!   Type resolution allows 255 parameters, 64 type parameters, 64 names per path and
//!   120 parts per type argument list, counting nested types. Kotlin limits type nesting
//!   to 40 levels and speculative lookahead to 400 tokens (e.g. `a < b`).
//! - Java syntax repair skips files over 512 KiB. Lombok name prediction limits reused
//!   type names, setter prefixes and explicit singular forms to 200 bytes each.
//! - Frigg's built-in indexer treats files over 2 MiB as unreadable and skips indexing when
//!   the [`Language::peak_memory`] estimate exceeds its memory allowance.
//!
//! # Known misclassifications
//!
//! - In `library { name }` without project arguments, `name` can link to an enclosing property
//!   even when an unknown lambda receiver shadows it.
//! - After `e = Own()` in a `try` or loop, `e.own()` can count as outside for a Kotlin variable
//!   declared as `Exception` or another library type. For `Any` or a project type it stays open.
//! - If both `if` branches assign a `Box` to `s: Shape`, `s.name()` can link to `Shape` rather
//!   than `Box`. A local function or object can retain `Box` despite a later reassignment.
//! - Java calls can link to Kotlin `@JvmSynthetic` functions despite their invisibility to Java.
//! - A Kotlin `size` property lacks an implementation link to a Java interface's `size()`
//!   redeclaration.
//! - Kotlin can infer argument types from candidate overloads. For `f(id(1))` it can choose
//!   `f(Byte)` where the resolver selects `f(Number)`. Kotlin can also prefer an overload
//!   that uses the result of `A::property` over one that ignores it.
//! - `import lib.*` may introduce a better overload than the linked project function.
//!
//! In broken code, an unimported project class can make `Buf.In` appear external. Parse errors
//! can redirect nested class references to inherited namesakes or calls in other files to the
//! wrong overload. An entirely unreadable module can appear external when its directories
//! omit part of the package name.

mod ast;
mod build;
mod builder;
mod calls;
mod code;
mod java;
mod kotlin;
mod lexer;
mod library;
mod lombok;
mod names;
mod project;
mod references;
mod repair;
mod resolve;
mod types;
mod view;

use std::borrow::Cow;

use frigg_scip::{Budget, Guess, Language, Role, Source, Symbols, View, Writer};
pub use lexer::ProtoMaps;
pub use library::is_library_name;

/// Resolves `.java`, `.kt` and `.kts` sources together. Scala, Groovy and Protobuf
/// files contribute possible names but do not produce documents.
#[derive(Debug, Clone, Copy, Default)]
pub struct Jvm;

fn is_code(path: &str) -> bool {
    let mut ends = [".java", ".kt", ".kts"].iter();
    ends.any(|end| path.ends_with(end))
}

/// Check `name` at byte `offset` against an explicit `BuildConfig` import and the
/// module's literal Kotlin DSL `namespace` and `buildConfigField` name.
/// This is evidence for a search, not a claim about the active build variant.
pub fn has_build_config_field(source: &str, offset: usize, name: &str, script: &str) -> bool {
    let tokens = lexer::lex(script);
    let word = |token: lexer::Lexeme| &script[token.start as usize..token.end as usize];
    let field = format!("\"{name}\"");
    if !tokens.windows(6).any(|args| {
        word(args[0]) == "buildConfigField"
            && word(args[1]) == "("
            && args[2].token == lexer::Token::Text
            && word(args[3]) == ","
            && word(args[4]) == field
            && word(args[5]) == ","
    }) {
        return false;
    }
    imports_generated_class(source, offset, name, script, &tokens, ".BuildConfig")
}

/// Check for an import of `Res` or `*` from Compose's `packageOfResClass` before
/// `name` at byte `offset`. An explicit `Res` import takes precedence over a wildcard.
/// This checks the import, not whether the resource exists.
pub fn has_compose_resource_import(source: &str, offset: usize, name: &str, script: &str) -> bool {
    imports_generated_class(source, offset, name, script, &lexer::lex(script), ".Res")
}

/// Return the module's literal Android namespace only when `buildFeatures` explicitly
/// enables view binding. Conflicting or unsupported settings yield `None`.
/// Groovy also allows `namespace 'app.ui'` and `viewBinding true` without `=`.
pub fn view_binding_namespace(script: &str) -> Option<&str> {
    use lexer::Token;

    // Kotlin tokenization doesn't recognize Groovy's multiline single-quoted strings.
    if script.contains("'''") {
        return None;
    }
    let tokens = lexer::lex(script);
    let word = |i: usize| &script[tokens[i].start as usize..tokens[i].end as usize];
    let starts = |i: usize| i == 0 || tokens[i].is_first || matches!(word(i - 1), "{" | ";");
    let mut blocks = Vec::new();
    let mut namespace = None;
    let mut enabled = false;
    for (i, token) in tokens.iter().enumerate() {
        match (token.token, word(i)) {
            (Token::Broken, _) => return None,
            (Token::Sign, "{") => blocks.push(if i > 0 && starts(i - 1) {
                word(i - 1)
            } else {
                ""
            }),
            (Token::Sign, "}") => {
                blocks.pop()?;
            }
            (Token::Word, key @ ("namespace" | "viewBinding")) => {
                let value = i + 1 + usize::from(word(i + 1) == "=");
                let next = tokens.get(value + 1)?;
                if !starts(i) || !(next.is_first || matches!(word(value + 1), ";" | "}")) {
                    return None;
                }
                match (blocks.as_slice(), key) {
                    (["android"], "namespace") if namespace.is_none() => {
                        let quote = match tokens[value].token {
                            Token::Text => '"',
                            Token::Char => '\'',
                            _ => return None,
                        };
                        namespace = Some(word(value).strip_prefix(quote)?.strip_suffix(quote)?);
                    }
                    (["android", "buildFeatures"], "viewBinding")
                        if !enabled && word(value) == "true" =>
                    {
                        enabled = true;
                    }
                    _ => return None,
                }
            }
            _ => {}
        }
    }
    (enabled && blocks.is_empty()).then_some(namespace?)
}

fn imports_generated_class(
    source: &str,
    offset: usize,
    name: &str,
    script: &str,
    tokens: &[lexer::Lexeme],
    suffix: &str,
) -> bool {
    let key = if suffix == ".Res" {
        "packageOfResClass"
    } else {
        "namespace"
    };
    let word = |token: lexer::Lexeme| &script[token.start as usize..token.end as usize];
    let mut assignments = tokens
        .windows(4)
        .filter(|row| word(row[0]) == key && word(row[1]) == "=");
    let Some(binding) = assignments.next() else {
        return false;
    };
    if assignments.next().is_some()
        || binding[2].token != lexer::Token::Text
        || !(binding[3].is_first || matches!(word(binding[3]), ";" | "}" | ""))
    {
        return false;
    }
    let namespace = word(binding[2]).trim_matches('"');
    let mut imported = None;
    let mut wildcard = false;
    for token in lexer::lex(source) {
        let (start, end) = (token.start as usize, token.end as usize);
        if end > offset {
            // A cursor in a comment or string must not borrow a nearby field's evidence.
            return start <= offset
                && &source[start..end] == name
                && imported.map_or(wildcard, |package| package == namespace);
        }
        if token.is_first && &source[start..end] == "import" {
            let line = source[end..].split(['\n', ';']).next().unwrap_or_default();
            let path = line.split_once("//").map_or(line, |(path, _)| path).trim();
            wildcard |= suffix == ".Res" && path.strip_suffix(".*") == Some(namespace);
            if let Some(package) = path.strip_suffix(suffix)
                && imported.replace(package).is_some()
            {
                return false;
            }
        }
    }
    false
}

/// Returns `None` if omitted declarations could change name resolution throughout the file.
fn read(path: &str, text: &str, budget: &Budget) -> Option<ast::Ast> {
    // Parsers treat NUL as EOF even inside string literals.
    let text = match text.contains('\0') {
        true => Cow::Owned(text.replace('\0', " ")),
        false => Cow::Borrowed(text),
    };
    let text = &*text;
    let ast = match path.ends_with(".java") {
        true if lexer::has_java_escapes(text) => return None,
        true => java::read(text, budget),
        false => kotlin::read(text, path.rsplit('/').next().unwrap_or(path), budget),
    };
    (!ast.is_cut).then_some(ast)
}

impl Language for Jvm {
    const NAME: &'static str = "jvm";
    const VERSION: u64 = 43;

    type Facts = ast::Facts;
    type Project = project::Project;
    type Question = project::Question;
    type Answer<'p> = project::Answer<'p>;

    fn role(&self, path: &str) -> Option<Role> {
        // Module descriptors do not declare classes.
        if path.ends_with("module-info.java") {
            return None;
        }
        let is_other = [".scala", ".groovy", ".proto"]
            .iter()
            .any(|end| path.ends_with(end));
        match is_code(path) {
            true => Some(Role::Source),
            false => is_other.then_some(Role::Manifest),
        }
    }

    fn library(&self) -> &[(&str, &str)] {
        library::FILES
    }

    fn can_guess(&self, guess: &Guess<'_>) -> bool {
        // Common assertion and builder names are poor evidence of a project reference.
        !["assertThat", "build"].contains(&guess.name) && !is_library_name(guess.name)
    }

    fn is_sure_of_outside(&self, _written: &str) -> bool {
        true
    }

    /// File count and size approximate declaration volume before parsing.
    fn peak_memory(&self, sizes: impl Iterator<Item = u64>) -> u64 {
        let (files, bytes) = sizes.fold((0, 0), |(files, bytes), size| (files + 1, bytes + size));
        (20 << 20) + files * (20 << 10) + bytes * 2
    }

    fn declare(&self, path: &str, text: &str, budget: &Budget) -> Option<ast::Facts> {
        if path.ends_with(".proto") {
            return budget.spend(text.len()).then(|| lexer::proto_types(text));
        }
        let Some(ast) = is_code(path).then(|| read(path, text, budget)).flatten() else {
            return Some(lexer::gap(path, text));
        };
        let mut facts = ast.facts;
        let mut classes = facts.classes.iter();
        if classes.any(|class| class.flags.has(ast::Flags::BROKEN)) {
            facts.words = lexer::names(path, text);
        }
        Some(facts)
    }

    fn project(
        &self,
        mut sources: Vec<Source<ast::Facts>>,
        symbols: &mut Symbols,
        budget: &Budget,
    ) -> project::Project {
        for source in &mut sources {
            source.facts.take_if(|facts| !facts.is_sound());
        }
        let library = library::FILES.len();
        let project = project::Project::new(&sources, library, symbols, budget);
        build::Build::new(&project, &sources, budget).all();
        project
    }

    fn answer<'p>(
        &self,
        project: &'p project::Project,
        question: &project::Question,
        budget: &Budget,
    ) -> Option<project::Answer<'p>> {
        // Charge for retaining the question in the file's incremental state.
        let _ = budget.spend(50);
        project.answer(question, budget)
    }

    fn resolve(&self, path: &str, text: &str, view: &View<'_, Self>, out: &mut Writer<'_, Self>) {
        resolve::resolve(path, text, view, out);
    }
}
