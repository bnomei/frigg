//! Reading the syntax tree.

use frigg_scip::Budget;
use frigg_syntax::{Node, Parser, Tree};
use rustc_hash::{FxHashMap, FxHashSet};

/// The syntax tree of a file, or `None` if the parser gave up.
pub fn parse(text: &str) -> Option<Tree> {
    let tree = Parser::new(frigg_grammar_goose::LANGUAGE.into()).parse(text)?;
    (!tree.parser_gave_up()).then_some(tree)
}

pub fn text<'t>(node: Node<'_>, source: &'t str) -> &'t str {
    source.get(node.byte_range()).unwrap_or_default()
}

/// The children with a field, without the commas between them.
pub fn all<'a>(node: Node<'a>, field: &str) -> impl Iterator<Item = Node<'a>> + use<'a> {
    node.children_by_field_name(field)
        .filter(|child| child.is_named())
}

/// The entries of the list in a field, such as `parameters`.
pub fn entries<'a>(node: Node<'a>, field: &str) -> impl Iterator<Item = Node<'a>> + use<'a> {
    let list = node.child_by_field_name(field);
    list.into_iter().flat_map(|list| list.named_children())
}

/// What a file declares, also next to code that is broken there.
pub struct Items<'a> {
    pub all: Vec<Item<'a>>,
    /// Variables that seem to be in a broken function. They could be outside of all functions, but
    /// hardly are.
    variables: Vec<Node<'a>>,
}

#[derive(Clone, Copy)]
pub struct Item<'a> {
    pub node: Node<'a>,
    /// Where broken code before it opens a brace. The item could be in a function that starts
    /// there, or a brace is missing.
    pub inside: Option<usize>,
}

impl<'a> Items<'a> {
    pub fn of(root: Node<'a>) -> Self {
        let mut all = Vec::<Item<'a>>::new();
        let mut variables = Vec::new();
        let mut depth = 0_u32;
        // The first brace that is open, and how many items there were before it.
        let mut open = (0, 0);
        let is_variable = |item: &Item<'_>| item.node.kind() == "variable_declaration";
        for (node, is_broken) in Self::parts(root) {
            match node.kind() {
                "{" if is_broken => {
                    if depth == 0 {
                        open = (node.start_byte(), all.len());
                    }
                    depth += 1;
                }
                // The parser did not see that the variables since the brace are in a function.
                "}" if is_broken && depth > 0 => {
                    depth -= 1;
                    if depth == 0 {
                        variables.extend(all.extract_if(open.1.., |item| is_variable(item)));
                    }
                }
                // Here it did not even see the brace that starts the function.
                "}" if is_broken => {
                    variables.extend(std::iter::from_fn(|| all.pop_if(|item| is_variable(item))));
                }
                _ if is_item(node) => all.push(Item {
                    node,
                    inside: (depth > 0).then_some(open.0),
                }),
                _ => {}
            }
        }
        if depth > 0 {
            variables.extend(all.extract_if(open.1.., |item| is_variable(item)));
        }
        let variables = variables
            .into_iter()
            .map(|item: Item<'_>| item.node)
            .collect();
        Self { all, variables }
    }

    /// Items of which nobody knows whether they are outside of functions.
    fn uncertain(&self) -> impl Iterator<Item = Node<'a>> {
        let inside = self.all.iter().filter(|item| item.inside.is_some());
        inside
            .map(|item| item.node)
            .chain(self.variables.iter().copied())
    }

    /// The parts of the file, and whether they are in broken code. If the parser found no way
    /// through the file, all of it is one error.
    fn parts(root: Node<'a>) -> impl Iterator<Item = (Node<'a>, bool)> {
        root.children().flat_map(move |node| {
            let is_broken = is_broken(node);
            let has_parts = is_broken || node.kind() == "extern_block";
            let alone = (!has_parts).then_some((node, root.is_error()));
            let more = has_parts.then(|| node.children().map(move |part| (part, is_broken)));
            alone.into_iter().chain(more.into_iter().flatten())
        })
    }
}

/// Whether the parser took the body of an `if`, a `match` or a loop for a part of its head, as in
/// `for x in list { … } { … }`. The compiler reads no struct literal and no block of a call there.
pub fn is_misread(node: Node<'_>, budget: &Budget) -> bool {
    let head = match node.kind() {
        "for_expression" => "iterable",
        "if_expression" | "while_expression" => "condition",
        "match_expression" => "value",
        _ => return false,
    };
    let mut pending = Vec::from_iter(node.child_by_field_name(head));
    while let Some(part) = pending.pop() {
        let has_braces =
            part.kind() == "struct_literal" || part.child_by_field_name("trailing").is_some();
        if has_braces || !budget.spend(1) {
            return true;
        }
        // Between brackets, both are allowed.
        pending.extend(
            part.children()
                .take_while(|part| !matches!(part.kind(), "(" | "[" | "{")),
        );
    }
    false
}

/// Words that mean something in one place only, and are names everywhere else.
const HALF_WORDS: &[&str] = &[
    "assert",
    "checkfree",
    "coro",
    "deprecated",
    "distinct",
    "fields",
    "from",
    "has_default",
    "holds_linear",
    "inline",
    "linear",
    "par",
    "pure",
    "reduce",
    "requires",
    "resume",
    "root",
    "same",
    "trusted",
    "types",
    "upto",
    "variants",
    "yield",
];

/// Whether a node is a name. Words such as `trusted` are names if no function comes after them, for
/// which the parser finds no place at the start of a statement. In broken code it also takes names
/// for words.
pub fn is_name(node: Node<'_>, source: &str) -> bool {
    let is_no_word = || {
        let text = text(node, source);
        let is_in_error = || node.parent().is_some_and(|parent| parent.is_error());
        let is_other = text != node.kind() || HALF_WORDS.contains(&text) && is_in_error();
        !node.is_named()
            && text.starts_with(is_word)
            && is_other
            && node.children().next().is_none()
    };
    let is_free = || {
        let rest = source
            .get(node.end_byte()..)
            .unwrap_or_default()
            .trim_start();
        node.parent().is_some_and(|parent| parent.is_error())
            && rest.starts_with(|next: char| next.is_ascii_punctuation())
    };
    match node.kind() {
        "identifier" => true,
        "function_modifier" => is_free(),
        _ => is_no_word(),
    }
}

/// What broken code could declare, although the tree does not say so.
#[derive(Default)]
pub struct Damage<'t> {
    pub names: Vec<&'t str>,
    /// Whether it could load files, or put the names of the file into a namespace.
    pub can_have_imports: bool,
    /// Whether a type could have more fields or variants.
    pub can_have_members: bool,
}

/// What the next name in broken code is.
#[derive(Clone, Copy, PartialEq)]
enum Next {
    Used,
    Declared,
    /// `let a, b`
    AllDeclared,
    /// Only `fn image::blur` declares another one.
    AfterDeclared,
}

impl<'t> Damage<'t> {
    pub fn of(root: Node<'_>, items: &Items<'_>, source: &'t str) -> Self {
        let mut damage = Self::default();
        for item in items.uncertain() {
            let names = declared_names(item)
                .into_iter()
                .map(|name| split_name(name).1);
            damage.names.extend(names.map(|name| text(name, source)));
        }
        for item in items
            .all
            .iter()
            .map(|item| item.node)
            .filter(|item| item.has_error())
        {
            let name = item.child_by_field_name("name");
            // The name of the item itself is known. But calls do not tell whether they mean a
            // function if its parameters are not.
            let body = item
                .child_by_field_name("body")
                .map_or(usize::MAX, |body| body.start_byte());
            let mut head = item
                .descendants()
                .take_while(|part| part.start_byte() < body);
            if matches!(item.kind(), "function_declaration" | "extern_member")
                && head.any(|part| part.is_error())
            {
                damage
                    .names
                    .extend(name.map(|name| text(split_name(name).1, source)));
            }
            let start = name.map_or(0, |name| name.end_byte());
            let parts = item.descendants().filter(|part| part.start_byte() >= start);
            let tokens = parts
                .filter_map(|part| token(part, source))
                .collect::<Vec<_>>();
            damage.add(&tokens, false);
            match item.kind() {
                "import_declaration" | "namespace_declaration" => damage.can_have_imports = true,
                "struct_declaration" | "enum_declaration" => damage.can_have_members = true,
                _ => {}
            }
        }
        let items = items
            .all
            .iter()
            .map(|item| item.node.byte_range())
            .collect::<FxHashSet<_>>();
        // One error can open a brace that another one closes.
        let mut tokens = Vec::new();
        for error in errors(root) {
            let mut end = 0;
            let parts = error.descendants().filter(|part| {
                if part.start_byte() >= end && is_item(*part) && items.contains(&part.byte_range())
                {
                    end = part.end_byte();
                }
                part.start_byte() >= end
            });
            tokens.extend(parts.filter_map(|part| token(part, source)));
            tokens.push((";", false));
        }
        damage.add(&tokens, true);
        damage
    }

    /// Adds the names after words that declare something. The parser can find something in the broken
    /// function before it although it is not there.
    ///
    /// Outside of all items, this also adds those that could be after such a word if it was not
    /// broken too.
    fn add(&mut self, tokens: &[(&'t str, bool)], is_outside: bool) {
        let mut next = Next::Used;
        let mut depth = 0_u32;
        let mut is_named = false;
        let mut last = "";
        for (text, is_name) in tokens {
            let is_type = matches!(last, ":" | "->" | "=" | "," | "<" | "(" | "[" | "as");
            last = text;
            next = match *text {
                "fn" | "struct" | "enum" | "type" => Next::Declared,
                "let" | "var" => Next::AllDeclared,
                // `rows: const Row[:]` declares nothing.
                "const" if !is_type => Next::AllDeclared,
                // Also in `fn ::blur`.
                "::" if matches!(next, Next::Declared | Next::AfterDeclared) => Next::Declared,
                "," if next == Next::AllDeclared => next,
                name if *is_name => {
                    let could_be = is_outside && depth == 0 && !is_named;
                    if could_be || matches!(next, Next::Declared | Next::AllDeclared) {
                        self.names.push(name);
                    }
                    if next == Next::Declared {
                        Next::AfterDeclared
                    } else {
                        next
                    }
                }
                _ => Next::Used,
            };
            // `const LIMIT: Size = 1` is wrong, but only `LIMIT` could be declared by it.
            let ends_names = !text.starts_with(is_word) && !matches!(*text, "::" | ",");
            is_named |= next != Next::Used || ends_names;
            match *text {
                "import" | "namespace" => self.can_have_imports = true,
                "{" => depth += 1,
                "}" => depth = depth.saturating_sub(1),
                _ => {}
            }
            if depth == 0 && matches!(*text, "}" | ";") {
                is_named = false;
            }
        }
    }
}

/// Where another function begins in the broken code of an item, but the parser did not see it. It can
/// take `fn` for a name or for the type of a function, or see a function without a body.
pub fn lost_function(item: Node<'_>, source: &str) -> Option<usize> {
    let starts = item.descendants().filter_map(|part| match part.kind() {
        "function_declaration" => {
            let has_body = part == item || part.child_by_field_name("body").is_some();
            (!has_body).then(|| part.end_byte())
        }
        kind => {
            let is_lost = part.is_error() || kind == "function_type" && has_gap(part);
            let mut parts = part.children().filter(|_| is_lost);
            let function = parts.find(|part| text(*part, source) == "fn")?;
            Some(function.start_byte())
        }
    });
    starts.min()
}

/// The variables that broken code in an item could declare, and where. In `( let a = 1`, the parser
/// can take `let` for a name, and in `let a == b` it leaves out `a`.
pub fn broken_variables<'t>(item: Node<'_>, source: &'t str) -> FxHashMap<&'t str, Vec<usize>> {
    let mut all = FxHashMap::<_, Vec<_>>::default();
    let mut add = |name, start| all.entry(name).or_default().push(start);
    let mut end = 0;
    // Whether the last word that declares something is in broken code.
    let mut word = None;
    // The names since the last statement, all of which could come before `=>`.
    let mut before = Vec::new();
    for part in item.descendants() {
        if part.is_error() {
            end = end.max(part.end_byte());
        }
        let Some((text, is_name)) = token(part, source) else {
            continue;
        };
        let is_broken = part.start_byte() < end;
        match text {
            "let" | "var" | "const" | "for" => word = Some(is_broken),
            "," => {}
            "=>" => {
                let names = before
                    .drain(..)
                    .filter(|(_, _, is_name_broken)| is_broken || *is_name_broken);
                names.for_each(|(name, start, _)| add(name, start));
            }
            "{" | "}" | ";" => {
                before.clear();
                word = None;
            }
            name if is_name => {
                if word.is_some_and(|is_word_broken| is_word_broken || is_broken) {
                    add(name, part.start_byte());
                }
                before.push((name, part.start_byte(), is_broken));
            }
            _ => word = None,
        }
    }
    all.values_mut().for_each(|starts| starts.sort_unstable());
    all
}

/// The names next to a word or value that the parser left out, and whether that comes before the name.
/// In `fn draw(row const Row&)`, where a colon is missing, it takes `Row` for the parameter.
pub fn names_at_gaps(root: Node<'_>, source: &str) -> FxHashMap<usize, bool> {
    let mut names = FxHashMap::default();
    let mut end = 0;
    // The last name, and whether something was left out that ends right here.
    let mut last_name = None;
    let mut is_after_gap = false;
    for part in root.descendants() {
        if part.is_error() {
            end = end.max(part.end_byte());
        }
        // Between two values with nothing in between, the parser puts in a comma.
        let is_comma = part.kind() == "," && part.byte_range().is_empty();
        let comma = is_comma.then_some(("", false));
        let Some((text, is_name)) = token(part, source).or(comma) else {
            continue;
        };
        let start = part.start_byte();
        let is_broken = is_comma || start < end;
        let is_value = text.starts_with(|first| is_word(first) || matches!(first, '"' | '\''));
        let changes_names = is_comma || is_value || matches!(text, ":" | "::");
        if is_broken
            && changes_names
            && let Some(name) = last_name
        {
            names.entry(name).or_insert(false);
        }
        if is_name && !is_broken && is_after_gap {
            names.insert(start, true);
        }
        last_name = (is_name && !is_broken).then_some(start);
        is_after_gap = is_broken && (changes_names || text == ".");
    }
    names
}

/// The broken code outside of all items.
pub fn errors(root: Node<'_>) -> impl Iterator<Item = Node<'_>> {
    let alone = root.is_error().then_some(root);
    let more = alone
        .is_none()
        .then(|| root.children().filter(|node| is_broken(*node)));
    alone.into_iter().chain(more.into_iter().flatten())
}

/// Whether nothing is certain about a node of the file. In `fn run( walk(1)`, the parser takes
/// `walk` for the name of the function.
fn is_broken(node: Node<'_>) -> bool {
    node.is_error()
        || is_item(node) && {
            let name = node
                .child_by_field_name("name")
                .map(|name| name.start_byte());
            name.zip(first_gap(node))
                .is_some_and(|(name, gap)| gap < name)
        }
}

/// Where the first code starts that the parser left out between the parts of a node.
pub fn first_gap(node: Node<'_>) -> Option<usize> {
    let mut parts = node.children().filter(|_| node.has_error());
    parts
        .find(|part| part.is_error())
        .map(|part| part.start_byte())
}

/// Whether the parser left out code between the parts of a node. For `p.list { d.name`, without the
/// brace, it can find `p.name`.
pub fn has_gap(node: Node<'_>) -> bool {
    first_gap(node).is_some()
}

fn is_word(first: char) -> bool {
    first == '_' || first.is_alphanumeric()
}

/// The text of a node without others in it, and whether it is a name.
fn token<'t>(node: Node<'_>, source: &'t str) -> Option<(&'t str, bool)> {
    // What the parser puts in where it misses something has no text.
    let is_alone = node.children().next().is_none() && !node.byte_range().is_empty();
    is_alone.then(|| (text(node, source), is_name(node, source)))
}

fn is_item(node: Node<'_>) -> bool {
    let kind = node.kind();
    matches!(kind, "extern_member" | "namespace_alias")
        || kind.ends_with("_declaration") && kind != "field_declaration"
}

/// The nodes that name what an item declares, in the order in which the facts have them: first the
/// item, and then its members. A function has none of its own here.
pub fn declared_names(item: Node<'_>) -> Vec<Node<'_>> {
    let mut names = Vec::new();
    match item.kind() {
        "struct_declaration" => {
            names.extend(item.child_by_field_name("name"));
            names.extend(
                item.child_by_field_name("body")
                    .into_iter()
                    .flat_map(field_names),
            );
        }
        "enum_declaration" => {
            names.extend(item.child_by_field_name("name"));
            for variant in variants(item) {
                names.extend(variant.child_by_field_name("name"));
                names.extend(
                    variant
                        .child_by_field_name("body")
                        .into_iter()
                        .flat_map(field_names),
                );
            }
        }
        "type_alias_declaration" | "function_declaration" | "extern_member" => {
            names.extend(item.child_by_field_name("name"));
        }
        "variable_declaration" => names.extend(all(item, "name")),
        _ => {}
    }
    names
}

fn field_names(list: Node<'_>) -> impl Iterator<Item = Node<'_>> {
    let fields = list
        .named_children()
        .filter(|field| field.kind() == "field_declaration");
    fields.filter_map(|field| field.child_by_field_name("name"))
}

pub fn variants(item: Node<'_>) -> impl Iterator<Item = Node<'_>> {
    item.named_children()
        .filter(|child| child.kind() == "enum_variant")
}

/// Namespace and name of `namespace::name`, where `Some(None)` stands for `::name`.
pub fn split_name(node: Node<'_>) -> (Option<Option<Node<'_>>>, Node<'_>) {
    if node.kind() != "scoped_identifier" {
        return (None, node);
    }
    let name = node.child_by_field_name("name").unwrap_or(node);
    (Some(node.child_by_field_name("namespace")), name)
}
