#![allow(clippy::panic)]

//! Regression tests for SCIP generation, timeouts, cache invalidation, and navigation coverage.

use super::*;
use serde_json::{Value, json};
use std::collections::BTreeMap;

mod adapters;
mod builtin_indexes;
mod discovery;
mod incremental;
mod lifecycle;
mod navigation;

fn generate_for_command_line(
    server: &FriggMcpServer,
    repository_id: &str,
    changed_paths: &[String],
) -> crate::mcp::types::WorkspacePreciseGenerationRunSummary {
    let begun = server.begin_precise_generation(repository_id, changed_paths, &[], None, 2);
    server.finish_precise_generation(begun.expect("the generation should begin"))
}

/// Unresolved names with plausible namesakes or enclosing definitions.
const FILES_WITH_OPEN_NAMES: [(&str, &str); 9] = [
    ("Cargo.toml", "[package]\nname = \"demo\"\n"),
    (
        "src/lib.rs",
        "pub struct Reel { pub size: u8 }\npub fn run() { // try empty()\nlet _ = missing().size;\n}\n\
         impl Reel {\npub fn empty() -> Self { missing() }\n}\n\
         impl Small for (Reel, u8) {\nfn small() -> Self { missing() }\n}\n\
         pub trait Small {\nfn small() -> Self;\n}\n\
         macro_rules! keep { ($($item:item)*) => { $($item)* } }\n\
         keep! { impl Reel {\npub fn kept() -> Self { missing() }\n} }\n\
         pub struct Case<T>(T);\n\
         macro_rules! wrap { (impl $t:ident $body:tt) => { impl Case<$t> $body } }\n\
         wrap! { impl Reel {\npub fn wrapped() -> Self { missing() }\n} }\n",
    ),
    (
        "main.goose",
        "import image;\nfn main() {}\nfn unused<T>(p: Pixel&, t: T) {}\n",
    ),
    ("image.goose", "namespace image;\nstruct Pixel { x: i64 }\n"),
    (
        "part.lua",
        "local part = {}\nfunction part:display() end\nreturn part\n",
    ),
    (
        "run.lua",
        "local function draw(widget)\n    widget:display()\nend\nreturn draw\n",
    ),
    (
        "ui.nim",
        "proc refresh() = discard\nproc script(): string =\n  \"\"\"refresh();\"\"\"\n",
    ),
    (
        "app/Cart.php",
        "<?php\nclass Cart { function price() {} }\n",
    ),
    (
        "resources/views/cart.blade.php",
        "<x-price.missing />\n<script>refresh();</script>\n<x-input :attributes=\"['x-on:change' => 'refresh()']\"\n    maxWidth=\"300\" />\n",
    ),
];

type QuestionBesideOpenNames = (&'static str, usize, Option<&'static str>);

fn ask_beside_open_names(
    questions: &[QuestionBesideOpenNames],
    mut check: impl FnMut(QuestionBesideOpenNames, &'static str, Value),
) {
    let files = BTreeMap::from(FILES_WITH_OPEN_NAMES);
    with_indexed_files(&FILES_WITH_OPEN_NAMES, |server| {
        for (path, line, text) in questions {
            let mut question = json!({"path": path, "line": line});
            if let Some(text) = text {
                question["column"] = json!(column_of(files[path], *line, text));
            }
            for (tool, answer) in navigation_answers(server, &question) {
                check((*path, *line, *text), tool, answer);
            }
        }
    });
}

/// Index the fixtures with built-in resolvers only, regardless of installed tools.
fn with_indexed_files(files: &[(&str, &str)], test: impl FnOnce(&FriggMcpServer)) {
    let bin_dir = temp_workspace_root("no-generators");
    with_fake_precise_generator_path(&bin_dir, || {
        let workspace_root = temp_workspace_root("navigation-indexed-files");
        for (path, contents) in files {
            let path = workspace_root.join(path);
            fs::create_dir_all(path.parent().expect("a file is in a directory"))
                .expect("failed to create a directory");
            fs::write(path, contents).expect("failed to write fixture");
        }
        let server = FriggMcpServer::new(
            FriggConfig::from_workspace_roots(vec![workspace_root.clone()])
                .expect("workspace root must produce valid config"),
        );
        let workspace = server.known_workspaces().remove(0);
        fs::create_dir_all(workspace_root.join(".frigg")).expect("failed to create a directory");
        crate::indexer::index_repository(
            &workspace.runtime_repository_id,
            &workspace.root,
            &workspace.db_path,
            IndexMode::Full,
        )
        .expect("the repository should be indexed");
        server
            .adopt_workspace(&workspace, true)
            .expect("server should adopt known workspace");
        generate_for_command_line(&server, &workspace.repository_id, &[]);
        test(&server);
        let _ = fs::remove_dir_all(&workspace_root);
    });
}

/// Tests select full responses by position, so tool order matters.
fn navigation_answers(server: &FriggMcpServer, question: &Value) -> Vec<(&'static str, Value)> {
    let runtime = tokio::runtime::Runtime::new().expect("runtime should start");
    let mut question = question.clone();
    question["response_mode"] = json!("full");
    macro_rules! ask {
        ($($tool:ident),*) => {
            vec![$({
                let params = serde_json::from_value(question.clone()).expect("a question is valid");
                let answer = runtime.block_on(server.$tool(Parameters(params)));
                let answer = answer.expect("there should be an answer").0;
                let answer = serde_json::to_value(answer).expect("an answer is JSON");
                (stringify!($tool), answer)
            }),*]
        };
    }
    ask![
        go_to_definition,
        find_declarations,
        find_references,
        find_implementations,
        incoming_calls,
        outgoing_calls
    ]
}

/// One-based byte column of the first match.
fn column_of(source: &str, line: usize, text: &str) -> usize {
    let line = source.lines().nth(line - 1).expect("the line exists");
    line.find(text).expect("the line has this text") + 1
}
