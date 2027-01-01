//! Classify SCIP occurrences using the same source checks for incoming, outgoing
//! and unresolved calls.
//! Incoming and outgoing rows keep the occurrence range in `call_*` fields so
//! repeated calls between the same two symbols remain distinct.

mod roc;

use super::*;
use crate::mcp::types::AnonymousCallbackLocation;
use roc::{collect_legacy_roc_calls, roc_callee_range, roc_indirect_callee};

/// Process occurrences in path order within one repository. Only the most recently
/// parsed file's call and pattern sites are cached, not its AST.
#[derive(Default)]
pub(in crate::mcp::server) struct CallSources {
    files: OccurrenceSources,
    parsed_path: String,
    callees: BTreeSet<PreciseRange>,
    uncertain_applications: BTreeSet<PreciseRange>,
    anonymous_callbacks: BTreeMap<PreciseRange, AnonymousCallbackLocation>,
    non_call_ends: BTreeSet<(usize, usize)>,
    kotlin_path: String,
    kotlin_locals: Vec<LocalCaller>,
}

struct LocalCaller {
    span: SourceSpan,
    name: String,
    site: crate::graph::PreciseOccurrenceRecord,
    stable_id: StableSymbolId,
    parent: Option<usize>,
}

impl CallSources {
    /// Match local bodies to exact SCIP definitions. A method in an object declared
    /// inside the local function still owns its own calls.
    fn local_caller(
        &mut self,
        graph: &SymbolGraph,
        root: &Path,
        occurrence: &crate::graph::PreciseOccurrenceRecord,
        outline: Option<&SymbolDefinition>,
    ) -> Option<&LocalCaller> {
        if self.kotlin_path != occurrence.path {
            self.kotlin_path.clone_from(&occurrence.path);
            self.kotlin_locals.clear();
            let id = &occurrence.repository_id;
            let path = Path::new(&occurrence.path);
            if !SymbolLanguage::Kotlin.matches_path(path)
                || !graph.is_file_of_own_index(id, &occurrence.path)
                || !graph.has_function_definition(id, &occurrence.path)
            {
                return None;
            }
            let source = self.files.of(root, occurrence)?;
            if source.text.len() > crate::settings::DEFAULT_MAX_FILE_BYTES {
                return None;
            }
            let mut parser =
                crate::languages::parser_for_path(SymbolLanguage::Kotlin, path).ok()?;
            let tree = parser.parse(&source.text)?;
            for node in tree.root_node().descendants() {
                let Some(name) = crate::languages::kotlin_local_function_name(node) else {
                    continue;
                };
                let range = call_name_range(name);
                let at = (range.start_line, range.start_column);
                let mut sites = graph
                    .precise_definitions_in(id, &occurrence.path, at..=at)
                    .filter(|site| site.range == range);
                if let (Some(site), None) = (sites.next(), sites.next())
                    && let Some(function) = graph.precise_symbol(id, &site.symbol)
                    && function.kind == "function"
                {
                    let mut parent = self.kotlin_locals.len().checked_sub(1);
                    while let Some(i) = parent {
                        let previous = &self.kotlin_locals[i];
                        if previous.span.end_byte > node.start_byte() {
                            break;
                        }
                        parent = previous.parent;
                    }
                    self.kotlin_locals.push(LocalCaller {
                        span: crate::indexer::source_span(node),
                        name: function.display_name,
                        stable_id: blake3::hash(site.symbol.as_bytes()).into(),
                        site,
                        parent,
                    });
                }
            }
        }
        // Declarations are in preorder. Skip earlier siblings even in generated files.
        let range = &occurrence.range;
        let end = self.kotlin_locals.partition_point(|local| {
            (local.span.start_line, local.span.start_column)
                <= (range.start_line, range.start_column)
        });
        let mut local = &self.kotlin_locals[end.checked_sub(1)?];
        while !FriggMcpServer::source_span_contains_precise_range(&local.span, range) {
            local = &self.kotlin_locals[local.parent?];
        }
        outline
            .is_none_or(|symbol| symbol.span.start_byte < local.span.start_byte)
            .then_some(local)
    }

    fn enclosing_anonymous_callback(
        &self,
        occurrence: &crate::graph::PreciseOccurrenceRecord,
    ) -> Option<AnonymousCallbackLocation> {
        // Some languages accept calls without parsing, leaving another file's sites cached.
        if self.parsed_path != occurrence.path {
            return None;
        }
        self.anonymous_callbacks.get(&occurrence.range).copied()
    }

    fn calls(
        &mut self,
        graph: &SymbolGraph,
        root: &Path,
        occurrence: &crate::graph::PreciseOccurrenceRecord,
        target: Option<&crate::graph::PreciseSymbolRecord>,
    ) -> bool {
        let path = Path::new(&occurrence.path);
        let language = SymbolLanguage::from_path(path);
        // Go's T(x) is a conversion when T names a type. Variables, parameters and fields
        // can still be callable.
        if language == Some(SymbolLanguage::Go)
            && let Some(target) = target
            && matches!(
                target.kind.as_str(),
                "type_parameter" | "type_alias" | "type" | "class" | "struct" | "interface"
            )
        {
            return false;
        }
        let Some(source) = self.files.of(root, occurrence) else {
            return false;
        };
        let range = &occurrence.range;
        // Overload signatures and property accessors are references to the primary
        // definition. Exclude only the name after `def`, not calls on the same line.
        if language == Some(SymbolLanguage::Python)
            && source
                .line(range.start_line.saturating_sub(1))
                .and_then(|line| line.get(..range.start_column.saturating_sub(1)))
                .and_then(|before| before.split_whitespace().next_back())
                == Some("def")
        {
            return false;
        }
        // Implicit calls use punctuation so the adjacent type or callable value keeps its link.
        let implicit_call = match language {
            Some(SymbolLanguage::Rust) => {
                source.text_at(range) == Some("!")
                    && target.is_some_and(|method| {
                        method.symbol == occurrence.symbol
                            && method.kind == "method"
                            && method.display_name == "write_fmt"
                    })
            }
            Some(SymbolLanguage::Roc) => {
                let written = source.text_at(range);
                matches!(
                    written,
                    Some(
                        "." | "\"" | "${" | "(" | "==" | "!=" | "<" | "<=" | ">" | ">=" | "+" | "-"
                    )
                ) || target.is_some_and(|callee| {
                    // Only a proven legacy application links `f!` to `f`, not `f!`.
                    callee.symbol == occurrence.symbol
                        && written.and_then(|name| name.strip_suffix('!'))
                            == Some(callee.display_name.as_str())
                })
            }
            Some(SymbolLanguage::Kotlin) => target.is_some_and(|method| {
                // The JVM index resolves the overload at the operator itself. A
                // reference to the same method by name (e.g. store::get) isn't a call.
                method.symbol == occurrence.symbol
                    && matches!(
                        method.kind.as_str(),
                        "method" | "function" | "static_method"
                    )
                    && matches!(
                        (source.text_at(range), method.display_name.as_str()),
                        (Some("(" | "{"), "invoke")
                            | (Some("["), "get" | "set")
                            | (Some("in" | "!in"), "contains")
                            | (Some("<" | "<=" | ">" | ">="), "compareTo")
                            | (Some("!"), "not")
                            | (Some("++"), "inc")
                            | (Some("--"), "dec")
                            | (Some("+"), "plus" | "unaryPlus")
                            | (Some("-"), "minus" | "unaryMinus")
                            | (Some("*"), "times")
                            | (Some("/"), "div")
                            | (Some("%"), "rem")
                            | (Some(".."), "rangeTo")
                            | (Some("..<"), "rangeUntil")
                            | (Some("+="), "plusAssign" | "plus")
                            | (Some("-="), "minusAssign" | "minus")
                            | (Some("*="), "timesAssign" | "times")
                            | (Some("/="), "divAssign" | "div")
                            | (Some("%="), "remAssign" | "rem")
                    )
            }),
            Some(SymbolLanguage::Nim) => {
                // With no target we're counting unresolved calls, not adding edges.
                source.text_at(range) == Some("[")
                    && target.is_none_or(|operator| {
                        operator.symbol == occurrence.symbol
                            && matches!(operator.display_name.as_str(), "[]" | "[]=")
                    })
            }
            _ => false,
        };
        if implicit_call && graph.is_file_of_own_index(&occurrence.repository_id, &occurrence.path)
        {
            return true;
        }
        let looks_called = source.calls(range);
        let lua_indirect = source.is_lua
            && !looks_called
            && source.text.len() <= crate::settings::DEFAULT_MAX_FILE_BYTES
            && source
                .line(range.end_line.saturating_sub(1))
                .and_then(|line| line.get(range.end_column.saturating_sub(1)..))
                .is_some_and(|suffix| {
                    let rest = suffix.trim_start();
                    rest.is_empty()
                        || rest.starts_with(')')
                        || rest.starts_with("--")
                        || rest.starts_with("or")
                });
        // Kotlin permits a trailing lambda in place of a parenthesized argument list.
        let kotlin_lambda = language == Some(SymbolLanguage::Kotlin)
            && !looks_called
            && source.text.len() <= crate::settings::DEFAULT_MAX_FILE_BYTES
            && source
                .line(range.end_line.saturating_sub(1))
                .and_then(|line| line.get(range.end_column.saturating_sub(1)..))
                .is_some_and(|suffix| suffix.trim_start().starts_with(['{', '/', '@', '<']));
        // Java `new T()` and Kotlin `T()` also reference the class. Keep only the
        // constructor edge, including for `T<A>()` and `T { ... }` on the AST path.
        // An implicit constructor has only the class reference.
        if (looks_called || kotlin_lambda)
            && matches!(
                language,
                Some(SymbolLanguage::Java | SymbolLanguage::Kotlin)
            )
            && let Some(target) = target
            && target.kind == "class"
            && is_symbol_of_own_index(&target.symbol)
            && graph
                .precise_reference_kinds_at(&occurrence.repository_id, &occurrence.path, *range)
                .any(|kind| kind == "constructor")
        {
            return false;
        }
        // Check the callee in the tree: `[` can index a collection in Go, and
        // `<` can start a comparison instead of type arguments in Goose.
        let instantiation = matches!(language, Some(SymbolLanguage::Go | SymbolLanguage::Goose))
            && !looks_called
            && target.is_some_and(|target| {
                matches!(target.kind.as_str(), "function" | "method")
                    && target.symbol == occurrence.symbol
            })
            && source.text.len() <= crate::settings::DEFAULT_MAX_FILE_BYTES
            && source
                .line(range.end_line.saturating_sub(1))
                .and_then(|line| line.get(range.end_column.saturating_sub(1)..))
                .is_some_and(|suffix| {
                    let open = if language == Some(SymbolLanguage::Go) {
                        '['
                    } else {
                        '<'
                    };
                    suffix.trim_start().starts_with([open, '/'])
                });
        // Nim's `x.T` converts like `T(x)`. A qualified type or routine still needs
        // a value receiver or explicit arguments; a field read is never a call.
        let nim_callee_candidate = language == Some(SymbolLanguage::Nim)
            && target.is_some_and(|target| {
                target.symbol == occurrence.symbol
                    && matches!(
                        target.kind.as_str(),
                        "function"
                            | "method"
                            | "macro"
                            | "type_alias"
                            | "enum"
                            | "struct"
                            | "class"
                            | "type_parameter"
                    )
            })
            && !looks_called
            && graph.is_file_of_own_index(&occurrence.repository_id, &occurrence.path);
        // A legacy application has no opening punctuation. The syntax tree also
        // distinguishes a record builder from `x <-1`.
        let roc_indirect = language == Some(SymbolLanguage::Roc)
            && source.text.len() <= crate::settings::DEFAULT_MAX_FILE_BYTES
            && source
                .line(range.end_line.saturating_sub(1))
                .and_then(|line| line.get(range.end_column.saturating_sub(1)..))
                .is_some_and(|suffix| {
                    suffix.starts_with("<-")
                        || suffix.is_empty()
                        || suffix.starts_with([' ', '\t', '#', '\\', ')', ',', ']', '}', '|'])
                });
        // `Variant(x)` can construct, destructure or apply a Roc type.
        let possible_constructor = matches!(
            language,
            Some(
                SymbolLanguage::Rust
                    | SymbolLanguage::Rattle
                    | SymbolLanguage::Roc
                    | SymbolLanguage::Blood
            )
        ) && looks_called
            && source.text.len() <= crate::settings::DEFAULT_MAX_FILE_BYTES
            && target.is_none_or(|target| {
                matches!(
                    target.kind.as_str(),
                    "struct" | "enum_member" | "constructor" | "unknown"
                ) || (language == Some(SymbolLanguage::Roc)
                    && matches!(target.kind.as_str(), "enum" | "type_alias"))
            });
        if let Some(language) = language
            && (language == SymbolLanguage::TypeScript
                || kotlin_lambda
                || lua_indirect
                || instantiation
                || nim_callee_candidate
                || roc_indirect
                || possible_constructor)
        {
            if self.parsed_path != occurrence.path {
                self.parsed_path.clone_from(&occurrence.path);
                self.callees.clear();
                self.uncertain_applications.clear();
                self.anonymous_callbacks.clear();
                self.non_call_ends.clear();
                if let Ok(mut parser) = crate::languages::parser_for_path(language, path)
                    && let Some(tree) = parser.parse(&source.text)
                {
                    // Call classification must see the same application heads as the resolver.
                    let legacy = language == SymbolLanguage::Roc
                        && crate::languages::legacy_roc_header(tree.root_node(), &source.text);
                    let recovered = if legacy {
                        frigg_scip_roc::recover_legacy_tree(&tree, &source.text)
                    } else {
                        None
                    };
                    let root = recovered.as_ref().unwrap_or(&tree).root_node();
                    let nodes = root.descendants();
                    if language == SymbolLanguage::Blood {
                        // Blood parses destructuring as calls. In preorder, the pattern
                        // ends before the arm guard, result or binding initializer.
                        let mut pattern_end = 0;
                        for node in nodes {
                            if node.field_name() == Some("pattern") {
                                pattern_end = node.end_byte();
                            } else if node.kind() == "is"
                                && let Some(test) =
                                    node.parent().filter(|n| n.kind() == "binary_expr")
                            {
                                pattern_end = test.end_byte();
                            }
                            if node.start_byte() < pattern_end
                                && matches!(node.kind(), "call_expr" | "generic_call_expr")
                                && let Some(name) = node.child_by_field_name("function")
                            {
                                let end = name.end_position();
                                self.non_call_ends.insert((end.row + 1, end.column + 1));
                            }
                        }
                    } else if possible_constructor || roc_indirect {
                        // Both checks share parsed_path, regardless of which site comes first.
                        if legacy {
                            collect_legacy_roc_calls(
                                root,
                                &source.text,
                                &mut self.callees,
                                &mut self.uncertain_applications,
                                &mut self.non_call_ends,
                            );
                            for span in frigg_scip_roc::legacy_local_calls(root, &source.text) {
                                let line = source.line_starts.partition_point(|&s| s <= span.start);
                                let base = source.line_starts[line - 1];
                                self.callees.insert(PreciseRange {
                                    start_line: line,
                                    start_column: span.start - base + 1,
                                    end_line: line,
                                    end_column: span.end - base + 1,
                                });
                            }
                        }
                        // Only whole-file retries masked tuple backpass bindings.
                        if recovered.is_some() && tree.root_node().is_error() {
                            for (colon, span) in
                                frigg_scip_roc::legacy_record_callees(root, &source.text)
                            {
                                self.callees.insert(roc_callee_range(colon, span));
                            }
                        }
                        for node in nodes {
                            if let Some(end) = non_call_name_end(node) {
                                self.non_call_ends.insert(end);
                            } else if language == SymbolLanguage::Roc {
                                if node.kind() == "bin_op_expr" {
                                    self.callees.extend(
                                        frigg_scip_roc::legacy_pipe_callees(node, &source.text)
                                            .map(call_name_range),
                                    );
                                } else if let Some(name) = roc_indirect_callee(node) {
                                    self.callees.insert(call_name_range(name));
                                }
                            }
                        }
                    } else if lua_indirect {
                        collect_lua_callees(nodes, &mut self.callees);
                    } else if kotlin_lambda {
                        self.callees.extend(nodes.filter_map(|call| {
                            if call.kind() != "call_expression" {
                                return None;
                            }
                            let callee = call.named_children().next()?;
                            let name = match callee.kind() {
                                "simple_identifier" => callee,
                                "navigation_expression" => {
                                    callee.named_children().last()?.named_children().last()?
                                }
                                _ => return None,
                            };
                            Some(call_name_range(name))
                        }));
                    } else if instantiation && language == SymbolLanguage::Goose {
                        self.callees.extend(nodes.filter_map(|call| {
                            if call.kind() != "call_expression" {
                                return None;
                            }
                            call.child_by_field_name("type_arguments")?;
                            let function = call.child_by_field_name("function")?;
                            let name = match function.kind() {
                                "identifier" => function,
                                "scoped_identifier" => function.child_by_field_name("name")?,
                                "field_expression" => function.child_by_field_name("field")?,
                                _ => return None,
                            };
                            Some(call_name_range(name))
                        }));
                    } else if instantiation {
                        self.callees
                            .extend(nodes.filter_map(go_instantiated_callee));
                    } else if nim_callee_candidate {
                        self.callees.extend(nodes.filter_map(|node| {
                            nim_callee(
                                node,
                                &source.text,
                                graph,
                                &occurrence.repository_id,
                                &occurrence.path,
                            )
                        }));
                    } else {
                        collect_typescript_calls(
                            nodes,
                            &source.text,
                            &mut self.callees,
                            &mut self.anonymous_callbacks,
                        );
                    }
                }
            }
            // The ordinary suffix check accepts spaces before parentheses. In
            // `pass f (arg)` those parentheses need not belong to `f`.
            if possible_constructor || roc_indirect && looks_called {
                return !self
                    .non_call_ends
                    .contains(&(range.end_line, range.end_column))
                    && (possible_constructor || !self.uncertain_applications.contains(range));
            }
            return self.callees.contains(range);
        }
        // Another mention on the same line may be a call even when this one isn't.
        // Keep the legacy name lookup only for external indexes without a usable word range.
        if let Some(target) = target
            && !source.is_lua
            && !crate::graph::is_local_symbol(&target.symbol)
            && !is_symbol_of_own_index(&target.symbol)
            && source.word_at(range).is_none()
        {
            let name = FriggMcpServer::precise_symbol_label(target);
            return source
                .line_calls(range.start_line.saturating_sub(1), &name)
                .unwrap_or(looks_called);
        }
        looks_called
    }
}

/// In `(condition and f or g)(x)` both `f` and `g` can be called. The left operand
/// of `and` only becomes the result when it is false or nil, neither callable.
fn collect_lua_callees<'a>(
    nodes: impl Iterator<Item = frigg_syntax::Node<'a>>,
    callees: &mut BTreeSet<PreciseRange>,
) {
    let mut stack = Vec::new();
    for call in nodes.filter(|node| node.kind() == "function_call") {
        let Some(name) = call.child_by_field_name("name") else {
            continue;
        };
        if name.kind() != "parenthesized_expression" || name.has_error() {
            continue;
        }
        stack.push(name);
        while let Some(expr) = stack.pop() {
            match expr.kind() {
                "parenthesized_expression" => {
                    stack.extend(expr.named_children().find(|node| !node.is_extra()));
                }
                "binary_expression" => {
                    let op = expr.child_by_field_name("operator").map(|op| op.kind());
                    if op == Some("or") {
                        stack.extend(expr.child_by_field_name("left"));
                    }
                    if matches!(op, Some("or" | "and")) {
                        stack.extend(expr.child_by_field_name("right"));
                    }
                }
                "dot_index_expression" => stack.extend(expr.child_by_field_name("field")),
                "identifier" => {
                    callees.insert(call_name_range(expr));
                }
                _ => {}
            }
        }
    }
}

/// Match the end of the name, before pattern arguments or type parameters.
fn non_call_name_end(node: frigg_syntax::Node<'_>) -> Option<(usize, usize)> {
    let name = match node.kind() {
        "tuple_struct_pattern" => {
            let path = node.child_by_field_name("type")?;
            path.child_by_field_name("type").unwrap_or(path)
        }
        "tag_pattern" => node.named_children().find(|child| child.kind() == "tag")?,
        // Legacy Roc can recover `result: Ok (f (x, y))` as a broken type.
        "apply_type" if !node.has_error() => node
            .named_children()
            .find(|child| child.kind() == "concrete_type")?,
        _ => return None,
    };
    let end = name.end_position();
    Some((end.row + 1, end.column + 1))
}

/// Go can parse `f[T]()` as a call on an index and `f[T](x)` as a conversion.
/// Take only the invoked name; the resolved symbol disambiguates both forms.
fn go_instantiated_callee(call: frigg_syntax::Node<'_>) -> Option<PreciseRange> {
    // The grammar can join `f[T]` and a parenthesized expression on the next line
    // as a conversion, but Go inserts a semicolon after the closing bracket.
    let split_conversion = |node: frigg_syntax::Node<'_>| {
        let ty = node.child_by_field_name("type")?;
        let open = node.children().find(|child| child.kind() == "(")?;
        Some(ty.end_position().row != open.start_position().row)
    };
    let mut callee = match call.kind() {
        "call_expression" => call.child_by_field_name("function")?,
        "type_conversion_expression" if !split_conversion(call)? => {
            call.child_by_field_name("type")?
        }
        _ => return None,
    };
    loop {
        callee = match callee.kind() {
            "parenthesized_expression" | "parenthesized_type" => {
                callee.named_children().find(|node| !node.is_extra())?
            }
            "type_conversion_expression" if split_conversion(callee)? => {
                callee.child_by_field_name("operand")?
            }
            _ => break,
        };
    }
    let function = match callee.kind() {
        "index_expression" => callee.child_by_field_name("operand")?,
        "generic_type" | "type_instantiation_expression" => callee.child_by_field_name("type")?,
        _ if call.child_by_field_name("type_arguments").is_some() => callee,
        _ => return None,
    };
    let name = match function.kind() {
        "identifier" | "type_identifier" => function,
        "selector_expression" => function.child_by_field_name("field")?,
        "qualified_type" => function.child_by_field_name("name")?,
        _ => return None,
    };
    Some(call_name_range(name))
}

/// Match the callee in `f x`, `alias.f[T](x)`, `x.f` or an operator expression.
fn nim_callee(
    node: frigg_syntax::Node<'_>,
    source: &str,
    graph: &SymbolGraph,
    repository_id: &str,
    path: &str,
) -> Option<PreciseRange> {
    if matches!(node.kind(), "infix_expression" | "prefix_expression") && !node.has_error() {
        return node.child_by_field_name("operator").map(call_name_range);
    }
    if node.kind() == "dot_generic_call" && !node.has_error() {
        return node.child_by_field_name("function").map(call_name_range);
    }
    if node.kind() == "call" && !node.has_error() {
        let function = node.child_by_field_name("function")?;
        let arguments = node
            .named_children()
            .find(|part| part.kind() == "argument_list")?;
        // Ordinary `f(x)` takes the fast path. Do not mistake `n-1` or
        // `f[T]-1` for a call just because the grammar supplies arguments.
        let bracketed = function.kind() == "bracket_expression"
            && function.child_by_field_name("right").is_some();
        if arguments.start_byte() == function.end_byte()
            && (!bracketed || source.get(arguments.byte_range())?.starts_with('-'))
        {
            return None;
        }
        // Peel only the invoked bracket, never a result index or a bare `f[T]`.
        // The resolved target kind excludes containers such as `handlers[i]()`.
        let function = if bracketed {
            function.child_by_field_name("left")?
        } else {
            function
        };
        let name = match function.kind() {
            "dot_expression" => function.child_by_field_name("right")?,
            _ => function,
        };
        return matches!(name.kind(), "identifier" | "accent_quoted")
            .then(|| call_name_range(name));
    }
    if node.kind() != "dot_expression" || node.has_error() {
        return None;
    }
    let left = node.child_by_field_name("left")?;
    let right = node.child_by_field_name("right")?;
    if !matches!(right.kind(), "identifier" | "accent_quoted") {
        return None;
    }
    // Only a simple name can denote a module. Require a known binding so that
    // `alias.f` as a function value never becomes `f(alias)`.
    if matches!(left.kind(), "identifier" | "accent_quoted") {
        let range = call_name_range(left);
        let mut kinds = graph.precise_reference_kinds_at(repository_id, path, range);
        match kinds.next() {
            Some("module" | "unknown") => return None,
            Some(_) if kinds.next().is_none() => {}
            // An implicit result has no declaration, but its type can resolve a routine.
            None if frigg_scip::Language::open_name(
                &frigg_scip_nim::Nim,
                source.get(left.byte_range())?,
            ) == "result"
                && graph
                    .open_name_at(repository_id, path, range.start_line, range.start_column)
                    .is_some() => {}
            _ => return None,
        }
    }
    Some(call_name_range(right))
}

/// Track function boundaries in preorder. A named function masks any outer callback;
/// a nested anonymous callback supplies its own location, not the outer one's.
fn collect_typescript_calls<'tree>(
    nodes: impl Iterator<Item = frigg_syntax::Node<'tree>>,
    source: &str,
    callees: &mut BTreeSet<PreciseRange>,
    callbacks: &mut BTreeMap<PreciseRange, AnonymousCallbackLocation>,
) {
    let mut scopes = Vec::new();
    for (index, node) in nodes.enumerate() {
        while scopes.pop_if(|(end, _)| *end == index).is_some() {}
        match node.kind() {
            "arrow_function"
            | "function_expression"
            | "generator_function"
            | "function_declaration"
            | "generator_function_declaration"
            | "method_definition" => {
                let callback = crate::languages::typescript_is_anonymous_callback(source, node)
                    .then(|| {
                        let start = node.start_position();
                        AnonymousCallbackLocation {
                            line: start.row + 1,
                            column: start.column + 1,
                        }
                    });
                scopes.push((index + node.descendants().len(), callback));
            }
            _ => {
                if let Some(range) = typescript_callee(node) {
                    callees.insert(range);
                    if let Some((_, Some(callback))) = scopes.last() {
                        callbacks.insert(range, *callback);
                    }
                }
            }
        }
    }
}

/// A method declaration also has a name followed by `(`. Only the function or constructor
/// of an invocation is a callee, not the receiver, type arguments or argument expressions.
fn typescript_callee(call: frigg_syntax::Node<'_>) -> Option<PreciseRange> {
    let mut callee = match call.kind() {
        "call_expression" => call.child_by_field_name("function")?,
        "new_expression" => call.child_by_field_name("constructor")?,
        _ => return None,
    };
    loop {
        let mut parts = callee.named_children().filter(|node| !node.is_extra());
        callee = match callee.kind() {
            "parenthesized_expression"
            | "non_null_expression"
            | "instantiation_expression"
            | "as_expression"
            | "satisfies_expression" => parts.next()?,
            "type_assertion" | "sequence_expression" => parts.last()?,
            "member_expression" => callee.child_by_field_name("property")?,
            "subscript_expression" => {
                // For obj["name"]() the indexer links the text inside the quotes, not
                // the object or a variable used as a computed key in obj[key]().
                callee = callee.child_by_field_name("index")?;
                if callee.kind() != "string" || callee.end_byte() < callee.start_byte() + 2 {
                    return None;
                }
                break;
            }
            "identifier" | "property_identifier" | "private_property_identifier" | "super" => break,
            _ => return None,
        };
    }
    Some(call_name_range(callee))
}

impl FriggMcpServer {
    /// Anchor each incoming row at the caller, or at the call site for file-level calls.
    /// The flag reports uncertain applications omitted from the rows, not guesses
    /// returned with heuristic precision.
    pub(in crate::mcp::server) fn precise_incoming_matches_from_occurrences(
        graph: &SymbolGraph,
        target_corpus: &RepositorySymbolCorpus,
        root: &Path,
        target_symbol_name: &str,
        precision: &str,
        precise_target: &crate::graph::PreciseSymbolRecord,
        occurrences: Vec<crate::graph::PreciseOccurrenceRecord>,
    ) -> (Vec<CallHierarchyMatch>, bool) {
        let mut sources = CallSources::default();
        let mut uncertain = false;
        let possible = graph.possible_goose_references(Some(precise_target));
        let mut symbols_of_files = SymbolsOfFiles::new();
        let mut matches = occurrences
            .into_iter()
            .filter_map(|occurrence| {
                if !sources.calls(graph, root, &occurrence, Some(precise_target)) {
                    uncertain |= sources.parsed_path == occurrence.path
                        && sources.uncertain_applications.contains(&occurrence.range);
                    return None;
                }
                let enclosing_symbol = Self::precise_enclosing_symbol_for_occurrence(
                    target_corpus,
                    root,
                    &occurrence,
                    &mut symbols_of_files,
                );
                let local = sources.local_caller(graph, root, &occurrence, enclosing_symbol);
                let (call_path, call_line, call_column, call_end_line, call_end_column) =
                    Self::precise_call_site_fields(root, &occurrence);
                let (source_symbol, path, line, column) = match (local, enclosing_symbol) {
                    (Some(local), _) => (
                        local.name.clone(),
                        local.site.path.clone(),
                        local.site.range.start_line,
                        local.site.range.start_column,
                    ),
                    (_, Some(symbol)) => {
                        let path = Self::relative_display_path(root, &symbol.path);
                        let id = &target_corpus.repository_id;
                        let start = (symbol.line, symbol.span.start_column);
                        let end = (symbol.span.end_line, symbol.span.end_column);
                        // An annotation can start a JVM outline on a different line.
                        // Only use the indexed name if it maps back to this caller.
                        let (line, column) =
                            if matches!(symbol.kind, SymbolKind::Function | SymbolKind::Method)
                                && Self::is_own_jvm_file(graph, id, &path)
                                && let Some(site) = graph
                                    .precise_definitions_in(id, &path, start..=end)
                                    .find(|site| site.range.is_name())
                                && let Some(target) = graph.precise_symbol(id, &site.symbol)
                                && Self::annotated_outline(target_corpus, graph, &target, &site)
                                    .is_some_and(|outline| outline.stable_id == symbol.stable_id)
                            {
                                (site.range.start_line, site.range.start_column)
                            } else {
                                start
                            };
                        (symbol.name.clone(), path, line, column)
                    }
                    // No declaration contains this call, so its file is the caller.
                    (None, None) => {
                        let path = Self::canonicalize_navigation_path(root, &occurrence.path);
                        let file = path.rsplit('/').next().unwrap_or(&path).to_owned();
                        let range = &occurrence.range;
                        (file, path, range.start_line, range.start_column)
                    }
                };
                let source_id = enclosing_symbol
                    .filter(|_| local.is_none())
                    .map(|symbol| symbol.stable_id);
                let (source_container, source_signature) = source_id
                    .map(|id| Self::symbol_context_for_stable_id(target_corpus, id))
                    .unwrap_or_default();
                Some(CallHierarchyMatch {
                    match_id: None,
                    target_ref: None,
                    source_stable_symbol_id: local
                        .map(|local| local.site.symbol.clone())
                        .or_else(|| source_id.map(|id| id.to_string())),
                    target_stable_symbol_id: None,
                    source_symbol,
                    target_symbol: if precise_target.display_name.is_empty() {
                        target_symbol_name.to_owned()
                    } else {
                        precise_target.display_name.clone()
                    },
                    repository_id: target_corpus.repository_id.clone(),
                    path,
                    line,
                    column,
                    relation: "calls".to_owned(),
                    source_container,
                    target_container: None,
                    source_signature,
                    target_signature: None,
                    precision: Some(
                        if possible(&occurrence) {
                            "heuristic"
                        } else {
                            precision
                        }
                        .to_owned(),
                    ),
                    call_path,
                    call_line,
                    call_column,
                    call_end_line,
                    call_end_column,
                    enclosing_anonymous_callback: sources.enclosing_anonymous_callback(&occurrence),
                    follow_up_structural: Vec::new(),
                })
            })
            .collect::<Vec<_>>();
        Self::sort_call_hierarchy_matches(&mut matches);
        matches.dedup_by(|left, right| {
            left.repository_id == right.repository_id
                && left.path == right.path
                && left.line == right.line
                && left.column == right.column
                && left.source_symbol == right.source_symbol
                && left.target_symbol == right.target_symbol
                && left.relation == right.relation
                && left.precision == right.precision
                && left.call_path == right.call_path
                && left.call_line == right.call_line
                && left.call_column == right.call_column
                && left.call_end_line == right.call_end_line
                && left.call_end_column == right.call_end_column
        });
        (matches, uncertain)
    }

    /// Count unresolved calls omitted from outgoing edges. `None` means the file lacks
    /// built-in coverage, not that every call resolved.
    pub(in crate::mcp::server) fn open_calls_in_symbol(
        graph: &SymbolGraph,
        corpus: &RepositorySymbolCorpus,
        root: &Path,
        symbol: &SymbolDefinition,
        occurrence_cache: &mut BTreeMap<String, Vec<crate::graph::PreciseOccurrenceRecord>>,
        sources: &mut CallSources,
    ) -> Option<usize> {
        let path = Self::canonicalize_navigation_path(root, &symbol.path.to_string_lossy());
        if !graph.is_file_of_own_index(&corpus.repository_id, &path) {
            return None;
        }
        let occurrences = occurrence_cache
            .entry(path.clone())
            .or_insert_with(|| graph.precise_occurrences_for_file(&corpus.repository_id, &path));
        let mut symbols_of_files = SymbolsOfFiles::new();
        let open_calls = occurrences.iter().filter(|occurrence| {
            let range = &occurrence.range;
            if !crate::graph::is_open_in_own_index(&occurrence.symbol)
                || !(symbol.language == SymbolLanguage::Kotlin
                    && symbol.kind == SymbolKind::Function
                    || Self::source_span_contains_precise_range(&symbol.span, range))
            {
                return false;
            }
            let outline = Self::precise_enclosing_symbol_for_occurrence(
                corpus,
                root,
                occurrence,
                &mut symbols_of_files,
            );
            let owner = sources
                .local_caller(graph, root, occurrence, outline)
                .map(|local| local.stable_id)
                .or_else(|| outline.map(|symbol| symbol.stable_id));
            owner == Some(symbol.stable_id) && sources.calls(graph, root, occurrence, None)
        });
        Some(open_calls.count())
    }

    /// Anchor outgoing rows at callee definitions. A call within the source span
    /// belongs to the selected body only if no nested declaration owns it instead.
    #[allow(clippy::too_many_arguments)]
    pub(in crate::mcp::server) fn precise_outgoing_matches_from_occurrences(
        graph: &SymbolGraph,
        target_corpus: &RepositorySymbolCorpus,
        root: &Path,
        source: &SymbolDefinition,
        coverage_mode: PreciseCoverageMode,
        precise_target: Option<&crate::graph::PreciseSymbolRecord>,
        occurrence_cache: &mut BTreeMap<String, Vec<crate::graph::PreciseOccurrenceRecord>>,
        sources: &mut CallSources,
    ) -> Vec<CallHierarchyMatch> {
        let precision = Self::precise_match_precision(coverage_mode);
        let id = &target_corpus.repository_id;
        let source_path = if let Some(target) = precise_target {
            let Some(definition) =
                graph.precise_definition_occurrence_for_symbol(id, &target.symbol)
            else {
                return Vec::new();
            };
            Self::canonicalize_navigation_path(root, &definition.path)
        } else {
            let path = Self::relative_display_path(root, &source.path);
            if !graph.is_file_of_own_index(id, &path) {
                return Vec::new();
            }
            path
        };
        let source_name = precise_target
            .map(|target| &target.display_name)
            .filter(|name| !name.is_empty())
            .unwrap_or(&source.name);
        let typescript = source.language == SymbolLanguage::TypeScript
            && graph.is_file_of_own_index(id, &source_path);
        let file_occurrences = occurrence_cache
            .entry(source_path.clone())
            .or_insert_with(|| {
                graph.precise_occurrences_for_file(&target_corpus.repository_id, &source_path)
            });
        let mut symbols_of_files = SymbolsOfFiles::new();
        let mut matches = file_occurrences
            .iter()
            .enumerate()
            .filter(|(_, occurrence)| !occurrence.is_definition())
            .filter_map(|(index, occurrence)| {
                let enclosing_symbol = Self::precise_enclosing_symbol_for_occurrence(
                    target_corpus,
                    root,
                    occurrence,
                    &mut symbols_of_files,
                );
                let local = sources.local_caller(graph, root, occurrence, enclosing_symbol);
                let owner = local
                    .map(|local| local.stable_id)
                    .or_else(|| enclosing_symbol.map(|symbol| symbol.stable_id));
                if owner != Some(source.stable_id) {
                    return None;
                }
                let local_id = local.and(precise_target);

                let mut callee_symbol =
                    graph.precise_symbol(&target_corpus.repository_id, &occurrence.symbol)?;
                if !sources.calls(graph, root, occurrence, Some(&callee_symbol)) {
                    return None;
                }
                // The marker has no declaration of its own. Redirect this edge,
                // leaving incoming calls to the lexical binding intact.
                if source.language == SymbolLanguage::Lua
                    && matches!(callee_symbol.kind.as_str(), "variable" | "object")
                    && graph.is_file_of_own_index(id, &occurrence.path)
                    && let Some(method) = graph.lua_dispatch_at(occurrence)
                {
                    callee_symbol = method;
                }
                // Destructuring keeps the local reference, but only the callback
                // gets an outgoing edge. An inline arrow has just the property key.
                let shorthand = typescript && {
                    let mut property = false;
                    let mut function = false;
                    for kind in
                        graph.precise_reference_kinds_at(id, &occurrence.path, occurrence.range)
                    {
                        property |= kind == "property";
                        function |= kind == "function";
                    }
                    if property
                        && crate::graph::is_local_symbol(&callee_symbol.symbol)
                        && matches!(callee_symbol.kind.as_str(), "constant" | "variable")
                    {
                        return None;
                    }
                    property && function
                };
                if shorthand && matches!(callee_symbol.kind.as_str(), "property" | "constant") {
                    return None;
                }
                let callee_definition = Self::precise_definition_occurrence_for_symbol(
                    graph,
                    &target_corpus.repository_id,
                    &callee_symbol.symbol,
                )?;
                // A selected row identifies the callee even if the call site alone
                // would still require confirmation of a single possible target.
                let possible = source.language == SymbolLanguage::Goose && {
                    let marker = frigg_scip::open_candidate_symbol("goose", &occurrence.symbol);
                    let mut at = occurrence.range;
                    at.end_line = at.start_line;
                    at.end_column = at.start_column;
                    file_occurrences
                        .binary_search_by(|entry| (entry.range, &entry.symbol).cmp(&(at, &marker)))
                        .is_ok()
                };
                let shared_call = source.language == SymbolLanguage::Goose
                    && (index > 0 && file_occurrences[index - 1].range == occurrence.range
                        || file_occurrences
                            .get(index + 1)
                            .is_some_and(|next| next.range == occurrence.range));
                let target_stable_symbol_id = (shorthand
                    || shared_call
                    || possible
                    || callee_symbol.kind == "constructor"
                        && matches!(
                            source.language,
                            SymbolLanguage::Java | SymbolLanguage::Kotlin
                        )
                        && is_symbol_of_own_index(&callee_symbol.symbol))
                .then(|| {
                    Self::corpus_symbol_of(target_corpus, graph, &callee_symbol, &callee_definition)
                        .map(|symbol| symbol.stable_id.to_string())
                        .unwrap_or_else(|| callee_symbol.symbol.clone())
                });
                let (source_container, source_signature) =
                    Self::symbol_context_for_stable_id(target_corpus, source.stable_id);
                let (call_path, call_line, call_column, call_end_line, call_end_column) =
                    Self::precise_call_site_fields(root, occurrence);
                Some(CallHierarchyMatch {
                    match_id: None,
                    target_ref: None,
                    source_stable_symbol_id: Some(local_id.map_or_else(
                        || source.stable_id.to_string(),
                        |target| target.symbol.clone(),
                    )),
                    target_stable_symbol_id,
                    source_symbol: source_name.clone(),
                    target_symbol: Self::precise_symbol_label(&callee_symbol),
                    repository_id: target_corpus.repository_id.clone(),
                    path: Self::canonicalize_navigation_path(root, &callee_definition.path),
                    line: callee_definition.range.start_line,
                    column: callee_definition.range.start_column,
                    relation: "calls".to_owned(),
                    source_container,
                    target_container: None,
                    source_signature,
                    target_signature: None,
                    precision: Some(if possible { "heuristic" } else { precision }.to_owned()),
                    call_path,
                    call_line,
                    call_column,
                    call_end_line,
                    call_end_column,
                    enclosing_anonymous_callback: sources.enclosing_anonymous_callback(occurrence),
                    follow_up_structural: Vec::new(),
                })
            })
            .collect::<Vec<_>>();
        Self::sort_call_hierarchy_matches(&mut matches);
        matches.dedup_by(|left, right| {
            left.repository_id == right.repository_id
                && left.path == right.path
                && left.line == right.line
                && left.column == right.column
                && left.source_symbol == right.source_symbol
                && left.target_symbol == right.target_symbol
                && left.relation == right.relation
                && left.precision == right.precision
                && left.call_path == right.call_path
                && left.call_line == right.call_line
                && left.call_column == right.call_column
                && left.call_end_line == right.call_end_line
                && left.call_end_column == right.call_end_column
        });
        matches
    }
}
