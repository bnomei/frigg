//! Writes `src/library.roc`: what the types that come with Roc declare, without code and comments.
//!
//! ```text
//! cargo run -p frigg-scip-roc --example library -- <roc>/src/build/roc/Builtin.roc \
//!     > crates/frigg-scip-roc/src/library.roc
//! ```
//!
//! The file of the compiler has one type with all others in it. Here they are at the top, and a
//! type that every file can use gets another name there if it is in one of them.

use std::collections::BTreeMap;

use frigg_syntax::{Node, Parser};

struct Writer<'a> {
    text: &'a str,
    out: String,
    /// Where each type is, as `Num.U8`. The one that is in the fewest others counts.
    places: BTreeMap<&'a str, String>,
}

/// The types that a file can use without an import.
const AUTOMATIC: &[&str] = &[
    "Bool",
    "Box",
    "Crypto",
    "Dec",
    "Dict",
    "Encoding",
    "F32",
    "F64",
    "Hasher",
    "I128",
    "I16",
    "I16x8",
    "I32",
    "I32x4",
    "I64",
    "I64x2",
    "I8",
    "I8x16",
    "Iter",
    "Json",
    "List",
    "Numeral",
    "Range",
    "Set",
    "Str",
    "Stream",
    "Try",
    "U128",
    "U16",
    "U16x8",
    "U32",
    "U32x4",
    "U64",
    "U64x2",
    "U8",
    "U8x16",
    "Utf16Problem",
    "Utf32Problem",
    "Utf8Problem",
];

/// The code of a node on one line, without comments.
fn flat(node: Node<'_>, text: &str) -> String {
    let mut out = String::new();
    let mut at = node.start_byte();
    let comments = node.descendants().filter(|part| {
        let kind = part.kind();
        kind == "line_comment" || kind == "doc_comment"
    });
    for comment in comments {
        out.push_str(&text[at..comment.start_byte()]);
        at = comment.end_byte();
    }
    out.push_str(&text[at..node.end_byte()]);
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

impl<'a> Writer<'a> {
    fn items(&mut self, around: Node<'_>, path: &str) {
        let depth = path.split('.').filter(|part| !part.is_empty()).count();
        for item in around.named_children() {
            let head = item.children().find(|part| part.kind() == "apply_type");
            match (item.kind(), head) {
                ("annotation_type_def" | "inferred_associated_annotation", _) if depth > 0 => {
                    self.line(depth, &flat(item, self.text));
                }
                ("alias_type_def" | "nominal_type_def" | "opaque_type_def", Some(head)) => {
                    let members = item
                        .children()
                        .find(|part| part.kind() == "nominal_methods");
                    let end = members.map_or(item.end_byte(), |members| members.start_byte());
                    let parts = item.children().filter(|part| {
                        part.start_byte() < end && !part.kind().ends_with("comment")
                    });
                    let parts: Vec<_> = parts.map(|part| flat(part, self.text)).collect();
                    let name = flat(head, self.text);
                    let name = name.split('(').next().unwrap_or("");
                    if name == "Builtin" {
                        continue;
                    }
                    let path = match path {
                        "" => name.to_owned(),
                        path => format!("{path}.{name}"),
                    };
                    let start = head.start_byte();
                    let name = &self.text[start..start + name.len()];
                    let known = self.places.get(name);
                    if known.is_none_or(|known| known.matches('.').count() > depth) {
                        self.places.insert(name, path.clone());
                    }
                    let line = parts.join(" ");
                    let Some(members) = members else {
                        self.line(depth, &line);
                        continue;
                    };
                    self.line(depth, &format!("{line}.{{"));
                    self.items(members, &path);
                    self.line(depth, "}");
                }
                _ => {}
            }
        }
    }

    fn line(&mut self, depth: usize, line: &str) {
        self.out.push_str(&"\t".repeat(depth));
        self.out.push_str(line);
        self.out.push('\n');
    }
}

fn main() {
    let path = std::env::args().nth(1).expect("the path of Builtin.roc");
    let text = std::fs::read_to_string(path).expect("a file");
    let mut parser = Parser::new(frigg_grammar_roc::LANGUAGE.into());
    let tree = parser.parse(&text).expect("a tree");
    assert!(
        !tree.root_node().has_error(),
        "the file has code that cannot be read"
    );
    let mut writer = Writer {
        text: &text,
        out: String::new(),
        places: BTreeMap::new(),
    };
    let root = tree.root_node();
    let all = root
        .named_children()
        .find(|item| item.kind() == "opaque_type_def");
    let all = all.and_then(|all| all.children().find(|part| part.kind() == "nominal_methods"));
    writer.items(all.expect("the type with all others"), "");
    writer.items(root, "");
    for name in AUTOMATIC {
        let place = writer.places.get(name).expect("a type that is there");
        if place.contains('.') {
            writer.line(0, &format!("{name} : {place}"));
        }
    }
    print!("{}", writer.out);
}
