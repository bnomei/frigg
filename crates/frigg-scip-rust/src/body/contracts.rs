//! Link Rattle contract reads to program arguments without treating proof
//! names as program paths, calls or members.

use rustc_hash::{FxHashMap, FxHashSet};

use super::{Body, Field, Kind, Node, NodeExt, Origin, Span, Target, Text};

pub(super) fn has_clauses(node: Node<'_>) -> bool {
    node.language() != frigg_grammar_rust::LANGUAGE.into()
        && node.iter_parts().any(reads_parameters)
}

fn reads_parameters(clause: Node<'_>) -> bool {
    clause.k() == Kind::ContractClause
        && clause.children().any(|token| {
            !token.is_named()
                && matches!(
                    token.kind(),
                    "requires" | "ensures" | "total_if" | "panics_only_if" | "canceled" | "always"
                )
        })
}

impl Body<'_, '_> {
    /// Use the same binding IDs as the body, before any of its `let` patterns.
    pub(super) fn contracts(&mut self, s: Text<'_>, node: Node<'_>, start: usize) {
        if !has_clauses(node) || !matches!(s.origin, Origin::Offset(0)) {
            return;
        }
        self.view
            .spend(self.variables.len() + self.removed_variables.len());
        let clauses = || {
            node.iter_parts()
                .filter(|part| part.k() == Kind::ContractClause)
        };
        let mut direct = FxHashSet::default();
        if let Some(list) = node
            .field(Field::Parameters)
            .filter(|list| !list.has_error())
        {
            for part in list.iter_parts() {
                let pattern = match part.k() {
                    Kind::SelfParameter => part.part(Kind::SelfValue),
                    Kind::Parameter => part.field(Field::Pattern),
                    _ => Some(part),
                };
                if let Some(name) = pattern
                    && matches!(name.k(), Kind::Identifier | Kind::SelfValue)
                {
                    direct.insert(name.place());
                }
            }
        }
        let mut parameters = FxHashMap::default();
        for var in &self.variables[start..] {
            let name = self.names.text(var.name);
            let span = self.out.locals[var.number as usize];
            let target = if direct.contains(&span) {
                Target::Local(var.number)
            } else {
                Target::Open
            };
            parameters
                .entry(name)
                .and_modify(|t| *t = Target::Open)
                .or_insert(target);
        }
        // A closure's clause only sees what it captures. Do not infer captures
        // from its proof, or select a conditional or competing ghost binding.
        for var in &self.variables[..start] {
            parameters
                .entry(self.names.text(var.name))
                .or_insert(Target::Open);
        }
        for (_, var) in &self.removed_variables {
            parameters.insert(self.names.text(var.name), Target::Open);
        }
        for clause in clauses().filter(|c| c.has_token("ghost")) {
            if let Some(name) = clause.field(Field::Name)
                && let Some(target) = parameters.get_mut(name.text(s.text))
            {
                *target = Target::Open;
            }
        }
        let before = self.out.contract_reads.len();
        for clause in clauses().filter(|&clause| reads_parameters(clause)) {
            let ensures = clause.has_token("ensures");
            let Some(text) = clause
                .field(Field::Body)
                .and_then(|body| body.part(Kind::ProofText))
            else {
                continue;
            };
            let io = clause.has_token("always")
                || clause
                    .field(Field::Name)
                    .is_some_and(|label| label.text(s.text) == "io");
            let certain = !clause.has_error() && self.view.spend(text.byte_range().len());
            reads(
                text.text(s.text),
                text.place().start,
                &mut self.out.contract_reads,
                certain,
                |word| {
                    if word == "result" && ensures || word == "io" && io || word == "tt" {
                        return None;
                    }
                    parameters.get(word).copied()
                },
            );
        }
        // A later `let` with the same spelling has no visibility in the contract.
        let uncertain: FxHashSet<_> = self.out.contract_reads[before..]
            .iter()
            .filter(|(_, target)| *target == Target::Open)
            .map(|(span, _)| &s.text[span.start as usize..span.end as usize])
            .collect();
        if !uncertain.is_empty() {
            for var in &self.variables {
                if uncertain.contains(self.names.text(var.name)) {
                    self.out.incomplete_locals.insert(var.number);
                }
            }
        }
    }
}

#[derive(Default)]
struct Group<'a> {
    open: &'a str,
    /// Number of shadows to retain when leaving the group.
    outer: usize,
    /// A product ends at `→`, but a surrounding lambda does not.
    product: Option<usize>,
    /// A possible `(name : type)` does not bind inside its own type.
    typed: Option<&'a str>,
}

/// Only recognize simple binder lists and their lexical extent. If a clause
/// needs proof-specific scope rules, keep possible argument reads open instead.
fn reads(
    text: &str,
    base: u32,
    out: &mut Vec<(Span, Target)>,
    mut certain: bool,
    parameter: impl Fn(&str) -> Option<Target>,
) {
    let start = out.len();
    let mut words = words(text).peekable();
    let mut groups = Vec::new();
    let mut group = Group::default();
    let mut binding = None;
    let mut shadowed = FxHashSet::default();
    let mut bindings = Vec::new();
    let mut field = false;
    let mut previous = "";
    let mut product_head = false;
    let starts_name =
        |s: &str| s.starts_with(|c: char| matches!(c, '_' | '«') || c.is_alphabetic());
    while let Some((at, word)) = words.next() {
        let after = std::mem::replace(&mut previous, word);
        let first = std::mem::take(&mut product_head);
        let qualified = std::mem::take(&mut field);
        let binder = binding == Some(groups.len());
        match word {
            "λ" | "∀" | "∃" => {
                group.product = None;
                binding = Some(groups.len());
            }
            "." | "," if binder => binding = None,
            "." | "::" => field = true,
            "(" | "[" | "{" | "⦃" => {
                certain &= !binder;
                // Only at the start of a component, not after an operand or projection.
                product_head = word == "("
                    && !qualified
                    && matches!(after, "" | "(" | "[" | "×" | "→" | "=" | "," | ".");
                groups.push(group);
                group = Group {
                    open: word,
                    outer: bindings.len(),
                    ..Group::default()
                };
            }
            "×" if group.product.is_some() => {
                certain &= !matches!(
                    words.peek(),
                    None | Some((_, ")" | "]" | "}" | "⦄" | "," | ";" | "×" | "→"))
                );
            }
            ")" | "]" | "}" | "⦄" | "," | ";" | "→" | "⊎" => {
                let product = group.product.take();
                let keep = if matches!(word, "→" | "⊎") {
                    // AnTT requires parentheses around a dependent product beside `⊎`.
                    certain &= word == "→" || product.is_none();
                    product.unwrap_or(bindings.len())
                } else {
                    group.outer
                };
                for name in bindings.drain(keep..) {
                    shadowed.remove(name);
                }
                if matches!(word, "," | ";" | "→" | "⊎") {
                    certain &= group.typed.is_none();
                    continue;
                }
                certain &= matches!(
                    (group.open, word),
                    ("(", ")") | ("[", "]") | ("{", "}") | ("⦃", "⦄")
                );
                let typed = group.typed;
                group = groups.pop().unwrap_or_default();
                if let Some(name) = typed {
                    certain &= matches!(words.peek(), Some((_, "×")));
                    if !certain {
                        continue;
                    }
                    group.product.get_or_insert(bindings.len());
                    if parameter(name).is_some() && shadowed.insert(name) {
                        bindings.push(name);
                    }
                }
            }
            "let" | "elim" | "do" | "where" | "coe" | "hcom" | "com" | "fcoe" | "tcoe"
            | "unfold" | ":" | "↦" | "←" | "@" | "|" => certain = false,
            "record" | "Type" | "in" | "data" | "open" | "module" | "package" => {}
            _ if qualified => {}
            _ => {
                let (at, word) = match word.strip_prefix('«').and_then(|s| s.strip_suffix('»')) {
                    Some(name) => (at + '«'.len_utf8(), name),
                    None => (at, word),
                };
                if first && starts_name(word) && words.next_if(|&(_, w)| w == ":").is_some() {
                    certain &= words
                        .peek()
                        .is_some_and(|&(_, ty)| ty == "(" || starts_name(ty));
                    group.typed = Some(word);
                    continue;
                }
                if shadowed.contains(word) {
                    continue;
                }
                let Some(target) = parameter(word) else {
                    continue;
                };
                if binder {
                    shadowed.insert(word);
                    bindings.push(word);
                } else if !matches!(words.peek(), Some((_, "=" | ":" | "↦" | "←"))) {
                    let start = base + at as u32;
                    let end = start + word.len() as u32;
                    out.push((Span { start, end }, target));
                }
            }
        }
    }
    if !certain || binding.is_some() || !groups.is_empty() {
        for (_, target) in &mut out[start..] {
            *target = Target::Open;
        }
    }
}

/// The proof scanner leaves one opaque token. In particular, `x-model`, `x'`,
/// `x?` and `x+y` are whole words, not Rust-token sequences containing `x`.
fn words(text: &str) -> impl Iterator<Item = (usize, &str)> {
    let boundary = |c: char| c.is_whitespace() || "(){}⦃⦄.;,@\"«»".contains(c);
    let mut chars = text.char_indices().peekable();
    std::iter::from_fn(move || {
        loop {
            let (at, c) = chars.next()?;
            match c {
                c if c.is_whitespace() => continue,
                '-' if chars.next_if(|&(_, c)| c == '-').is_some() => {
                    chars.find(|&(_, c)| c == '\n');
                    continue;
                }
                '{' if chars.next_if(|&(_, c)| c == '-').is_some() => {
                    let mut depth = 1;
                    while depth > 0 {
                        match chars.next()?.1 {
                            '{' if chars.next_if(|&(_, c)| c == '-').is_some() => depth += 1,
                            '-' if chars.next_if(|&(_, c)| c == '}').is_some() => depth -= 1,
                            _ => {}
                        }
                    }
                    continue;
                }
                '"' | '«' => {
                    let end = if c == '«' { '»' } else { '"' };
                    loop {
                        let c = chars.next()?.1;
                        if c == end {
                            break;
                        }
                        if c == '\\' {
                            chars.next()?;
                        }
                    }
                    if c == '"' {
                        continue;
                    }
                }
                c if !boundary(c) => {
                    while chars
                        .next_if(|&(at, c)| !boundary(c) && !text[at..].starts_with("--"))
                        .is_some()
                    {}
                }
                _ => {}
            }
            let end = chars.peek().map_or(text.len(), |&(end, _)| end);
            return Some((at, &text[at..end]));
        }
    })
}
