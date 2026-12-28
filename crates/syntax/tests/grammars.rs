//! Every grammar crate of the workspace works with the runtime.
#![allow(clippy::unwrap_used)]

use std::sync::Arc;

use frigg_syntax::{Language, Parser, Query};
use frigg_syntax_tables::LanguageFn;

/// Each grammar with a file, and the kind of its first named node.
const GRAMMARS: [(LanguageFn, &str, &str); 13] = [
    (
        frigg_grammar_blood::LANGUAGE,
        "const A: u32 = 1u32\n",
        "const_item",
    ),
    (frigg_grammar_go::LANGUAGE, "package a\n", "package_clause"),
    (
        frigg_grammar_goose::LANGUAGE,
        "fn a() { return b from a; /* /* */ */ }\n",
        "function_declaration",
    ),
    (
        frigg_grammar_java::LANGUAGE,
        "class A {}\n",
        "class_declaration",
    ),
    (
        frigg_grammar_kotlin::LANGUAGE,
        "class A {}\n",
        "class_declaration",
    ),
    (
        frigg_grammar_lua::LANGUAGE,
        "local a = [[b]]\n",
        "variable_declaration",
    ),
    (frigg_grammar_nim::LANGUAGE, "let a = 1\n", "let_section"),
    (frigg_grammar_php::LANGUAGE, "<?php echo 1;\n", "php_tag"),
    (
        frigg_grammar_python::LANGUAGE,
        "def a():\n  pass\n",
        "function_definition",
    ),
    (frigg_grammar_roc::LANGUAGE, "a = 1\n", "value_declaration"),
    (
        frigg_grammar_rust::LANGUAGE,
        "fn a() { r#\"b\"#; }\n",
        "function_item",
    ),
    (
        frigg_grammar_typescript::LANGUAGE_TSX,
        "let a = <b>c</b>;\n",
        "lexical_declaration",
    ),
    (
        frigg_grammar_typescript::LANGUAGE_TYPESCRIPT,
        "let a: b;\n",
        "lexical_declaration",
    ),
];

#[test]
fn tables_are_consistent() {
    for (language, ..) in GRAMMARS {
        let tables = language.tables();
        assert_eq!(tables.validate(), Ok(()), "{tables:?}");
    }
}

#[test]
fn files_parse_without_errors() {
    for (language, source, kind) in GRAMMARS {
        let language = Language::from(language);
        let tree = Parser::new(language).parse(source).unwrap();
        let root = tree.root_node();
        assert!(!root.has_error(), "{language:?}: {source}");
        assert_eq!(root.named_children().next().unwrap().kind(), kind);
        let query = Query::new(language, &format!("({kind}) @a"), Arc::default()).unwrap();
        assert_eq!(query.captures(&tree, source.as_bytes()).count(), 1);
    }
}

/// PHP ends a heredoc or nowdoc at the first line that starts with its word, unless a longer name
/// starts with it.
#[test]
fn php_heredocs_end_where_php_ends_them() {
    let heredocs = [
        ("<<<'YAML'\na: 1\nYAML", ["]", " ]", ", 2]", " => 1]"]),
        ("<<<YAML\n  a: $b\n  YAML", ["]", " ]", "\n]", "\n, 2]"]),
        ("<<<A\nA", [".'b']", " . 'b']", "[0]]", "/* c */]"]),
        ("<<<'A'\r\n\r\n\tx\r\n\tA", ["]", "?? 1]", "\t]", "// c\n]"]),
        // The word inside a line, or as the start of a longer name.
        (
            "<<<A\nA1 Aé\nx A;\n$b A]\n{$b} A)\n\\n A\n$b[0] A.\nA",
            ["]", ", 2]", " ]", "->b]"],
        ),
        (
            "<<<'A'\nA1 Aé\nx A;\n$b A]\n\u{c}A\n.A\nA",
            ["]", " ]", ", 2]", "\n]"],
        ),
    ];
    let mut parser = Parser::new(frigg_grammar_php::LANGUAGE.into());
    for (heredoc, rests) in heredocs {
        for rest in rests {
            let source = format!("<?php\nf(['a', {heredoc}{rest}); $c = 1;\n");
            let tree = parser.parse(&source).unwrap();
            assert!(!tree.root_node().has_error(), "{source}");
            let found: Vec<_> = (tree.root_node().descendants())
                .filter(|node| matches!(node.kind(), "heredoc" | "nowdoc"))
                .map(|node| &source[node.byte_range()])
                .collect();
            assert_eq!(found, [heredoc], "{source}");
        }
    }
    let nested = "<?php\n$a = <<<A\n{$b[<<<B\nc\nB]}\nA; $c = 1;\n";
    let tree = parser.parse(nested).unwrap();
    assert!(!tree.root_node().has_error(), "{nested}");
}
