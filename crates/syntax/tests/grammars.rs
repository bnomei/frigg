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
