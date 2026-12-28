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

/// C goes on without end on these texts. They are not files, because `frigg index` of 0.11.0 and before
/// would never finish on this repository.
#[test]
fn a_parse_without_an_end_gives_one_error() {
    for (language, source) in [
        (
            frigg_grammar_typescript::LANGUAGE_TSX,
            concat!(
                "({\n",
                "rn (\n",
                "     <ol  gap-1\">       {ap((fram) => (\n",
                "        <>\n",
                "      <TraceCoble>\n",
                "    </Trace>\n",
                "  )\n",
                "}\n",
                "x:15:23)(node_mot.js:14985:8)t o t ",
            ),
        ),
        (
            frigg_grammar_kotlin::LANGUAGE,
            "n(!()!I>I<!(}/*();}/* */ */",
        ),
        (frigg_grammar_java::LANGUAGE, "($($(|$(|$(|n;"),
    ] {
        let mut parser = Parser::new(language.into());
        let tree = parser.parse(source).unwrap();
        assert_eq!(
            shape(tree.root_node()),
            format!("(ERROR 0-{})", source.len())
        );
        assert!(tree.root_node().has_error() && tree.parser_gave_up());
        let empty = parser.parse("").unwrap();
        assert!(!empty.root_node().has_error() && !empty.parser_gave_up());
    }
}

/// The parser copies the start of these lists again and again. The first one needs 6 KB of memory
/// for each byte, and has to free it on the way.
#[test]
fn a_parse_that_copies_much_has_a_tree() {
    let constants: String = (0..200)
        .map(|i| format!("const N_{i}* = cint({i})\n"))
        .collect();
    for (language, source, kind, count) in [
        (
            frigg_grammar_nim::LANGUAGE,
            format!("const A* = cint(5\n{constants}"),
            "call",
            200,
        ),
        // The tokens of strings have states of the scanner.
        (
            frigg_grammar_python::LANGUAGE,
            format!(
                "class A:\n  def f(self:\n{}",
                "    y = f\"{a}b\"\n    if y: z\n".repeat(50)
            ),
            "string",
            50,
        ),
        // Errors on every line.
        (
            frigg_grammar_rust::LANGUAGE,
            "fn f(){g(1);}\n ) ".repeat(3_000),
            "function_item",
            3_000,
        ),
        // No error, but the grammar can read it in two ways.
        (
            frigg_grammar_blood::LANGUAGE,
            format!("fn a() {{ {}1 }}\n", "return ".repeat(1_000)),
            "return_expr",
            1_000,
        ),
    ] {
        let tree = Parser::new(language.into()).parse(&source).unwrap();
        let nodes = tree.root_node().descendants();
        assert_eq!(nodes.filter(|node| node.kind() == kind).count(), count);
    }
}

/// The scanners of these grammars keep the open blocks and strings, which the parser has to find
/// again after it went back.
#[test]
fn recovery_restores_the_state_of_the_scanner() {
    for (language, source, expected) in [
        (
            frigg_grammar_python::LANGUAGE,
            "def f():\n  if a:\n    b = f\"{c\n    d = \"e\"\n  g\n",
            "(module 0-46 (function_definition 0-45 (def 0-3) (identifier 4-5) (parameters \
             5-7 (( 5-6) () 6-7)) (: 7-8) (block 11-45 (if_statement 11-45 (if 11-13) \
             (identifier 14-15) (: 15-16) (ERROR 21-45 (identifier 21-22) (= 23-24) \
             (string_start 25-27) ({ 27-28) (ERROR 28-37 (identifier 28-29) (identifier \
             34-35) (= 36-37)) (string 38-41 (string_start 38-39) (string_content 39-40) \
             (string_end 40-41)) (identifier 44-45)) (block 45-45)))))",
        ),
        (
            frigg_grammar_kotlin::LANGUAGE,
            "val a = \"${f(1}\"\nval b = \"\"\"c$d\"\"\"\n",
            "(source_file 0-35 (property_declaration 0-16 (binding_pattern_kind 0-3 (val \
             0-3)) (variable_declaration 4-5 (simple_identifier 4-5)) (= 6-7) \
             (string_literal 8-16 (${ 9-11) (interpolated_expression 11-14 (call_expression \
             11-14 (simple_identifier 11-12) (call_suffix 12-14 (value_arguments 12-14 (( \
             12-13) (value_argument 13-14 (integer_literal 13-14)) (MISSING ) 14-14))))) (} \
             14-15))) (property_declaration 17-34 (binding_pattern_kind 17-20 (val 17-20)) \
             (variable_declaration 21-22 (simple_identifier 21-22)) (= 23-24) \
             (string_literal 25-34 (string_content 28-29) ($ 29-30) \
             (interpolated_identifier 30-31))))",
        ),
        (
            frigg_grammar_nim::LANGUAGE,
            "if a:\n  if b:\n    c)\n  d\ne\n",
            "(source_file 0-27 (if 0-19 (if 0-2) (identifier 3-4) (: 4-5) (statement_list \
             5-19 (if 8-19 (if 8-10) (identifier 11-12) (: 12-13) (statement_list 13-19 \
             (identifier 18-19))))) (ERROR 19-24 () 19-20) (identifier 23-24)) (identifier \
             25-26))",
        ),
    ] {
        let tree = Parser::new(language.into()).parse(source).unwrap();
        assert_eq!(shape(tree.root_node()), expected, "{source}");
    }
}
