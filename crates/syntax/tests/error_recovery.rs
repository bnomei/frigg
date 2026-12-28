//! Trees of files with syntax errors, as C Tree-sitter 0.26.13 returns them.
#![allow(clippy::unwrap_used)]

mod json;

use frigg_syntax::{Node, Parser};

fn shape(node: Node<'_>) -> String {
    let missing = if node.is_missing() { "MISSING " } else { "" };
    let children: Vec<_> = node
        .children()
        .map(|child| format!(" {}", shape(child)))
        .collect();
    let (kind, range) = (node.kind(), node.byte_range());
    format!(
        "({missing}{kind} {}-{}{})",
        range.start,
        range.end,
        children.concat()
    )
}

#[test]
fn recovery_matches_c() {
    for (source, expected) in [
        // A second wrong token after a recovery continues the same error.
        (
            "{1x",
            "(document 0-3 (ERROR 0-3 ({ 0-1) (number 1-2) (ERROR 2-3)))",
        ),
        // An error costs as much as before when a later one takes it in.
        (
            "1{1",
            "(document 0-3 (number 0-1) (object 1-2 ({ 1-2) (MISSING } 2-2)) (number 2-3))",
        ),
        (
            "[,1",
            "(document 0-3 (array 0-3 ([ 0-1) (ERROR 1-2 (, 1-2)) (number 2-3) (MISSING ] 3-3)))",
        ),
    ] {
        let tree = json::parse(source);
        assert_eq!(shape(tree.root_node()), expected, "{source}");
    }
}

/// C goes on without end on the first three files, and takes four times as long for twice as many
/// `return`.
#[test]
fn a_parse_that_takes_too_much_memory_gives_one_error() {
    let tsx = frigg_grammar_typescript::LANGUAGE_TSX;
    let kotlin = frigg_grammar_kotlin::LANGUAGE;
    let java = frigg_grammar_java::LANGUAGE;
    let blood = frigg_grammar_blood::LANGUAGE;
    let nested = |depth| format!("fn a() {{ {}1 }}\n", "return ".repeat(depth));
    for (language, source) in [
        (tsx, include_str!("endless.tsx").to_owned()),
        (kotlin, "n(!()!I>I<!(}/*();}/* */ */".to_owned()),
        (java, "($($(|$(|$(|n;".to_owned()),
        (blood, nested(2_000)),
    ] {
        let mut parser = Parser::new(language.into());
        let tree = parser.parse(&source).unwrap();
        assert_eq!(
            shape(tree.root_node()),
            format!("(ERROR 0-{})", source.len())
        );
        assert!(tree.root_node().has_error());
        assert!(!parser.parse("").unwrap().root_node().has_error());
    }
    let tree = Parser::new(blood.into()).parse(nested(200)).unwrap();
    assert!(!tree.root_node().has_error());
}

/// It takes 850 bytes of memory for each byte.
#[test]
fn a_file_with_an_error_on_every_line_has_a_tree() {
    let source = "fn f(){g(1);}\n ) ".repeat(3_000);
    let tree = Parser::new(frigg_grammar_rust::LANGUAGE.into())
        .parse(&source)
        .unwrap();
    let functions = tree.root_node().descendants();
    let functions = functions.filter(|node| node.kind() == "function_item");
    assert_eq!(functions.count(), 3_000);
}
