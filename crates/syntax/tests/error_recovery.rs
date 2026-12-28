//! Trees of files with syntax errors, as C Tree-sitter 0.26.13 returns them.
#![allow(clippy::unwrap_used)]

mod json;

use frigg_syntax::Node;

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
