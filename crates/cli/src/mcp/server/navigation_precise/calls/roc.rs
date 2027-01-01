//! Distinguish Roc application heads from arguments when syntax recovery splits an expression.

use std::collections::BTreeSet;

use super::{PreciseRange, call_name_range};

/// Convert a recovered name's byte span to one-based line columns using a
/// surviving delimiter on the same line.
pub(super) fn roc_callee_range(
    anchor: frigg_syntax::Node<'_>,
    span: std::ops::Range<usize>,
) -> PreciseRange {
    let mut range = call_name_range(anchor);
    range.start_column = range.start_column + span.start - anchor.start_byte();
    range.end_column = range.start_column + span.len();
    range
}

/// Recover legacy Roc calls and track uncertain heads separately from callees.
/// Recovery can split `pattern -> Pages.render { post, }` just before the argument.
/// Require an expression head: in `pass Pages.render data` the same adjacency
/// does not establish that `render` is called. An arrow alone supplies no argument.
pub(super) fn collect_legacy_roc_calls(
    root: frigg_syntax::Node<'_>,
    source: &str,
    callees: &mut BTreeSet<PreciseRange>,
    uncertain: &mut BTreeSet<PreciseRange>,
    non_call_ends: &mut BTreeSet<(usize, usize)>,
) {
    let record_argument = |node: frigg_syntax::Node<'_>| {
        node.kind() == "record_expr"
            && source[node.byte_range()].starts_with('{')
            && source[node.byte_range()].ends_with('}')
    };
    // Bound reparsing across nested, overlapping conditional arms to one file pass.
    let mut remaining = source.len() + root.descendants().len();
    // A broken record update flattens the next functions into a block. Within
    // that block, `when f x`, `-> f { ... }` and `(f x y)` still have a head.
    for block in root.descendants().filter(|node| {
        matches!(
            node.kind(),
            "match_branch" | "bin_op_expr" | "variable_expr" | "record_expr" | "interpolation_char"
        ) || matches!(
            node.kind(),
            "body_expression" | "match_expr" | "if_expr" | "operator_as_function_expr"
        ) && node.has_error()
            || node.is_error()
                && node
                    .parent()
                    .is_some_and(|p| p.kind() == "parenthesized_expr")
    }) {
        if block.kind() == "interpolation_char" {
            // Legacy `$(f x y)` has one expression per term. Only the head is
            // applied, even when `x` precedes parentheses in `$(f x (y))`.
            let mut terms = block.named_children().filter(|n| !n.is_extra()).peekable();
            if !block.has_error()
                && source[block.byte_range()].starts_with("$(")
                && let Some(head) = terms.next()
                && head.kind() == "variable_expr"
                && terms
                    .peek()
                    .is_some_and(|arg| head.end_byte() < arg.start_byte())
                && let Some(name) = head.named_children().find(|n| n.kind() == "identifier")
            {
                callees.insert(call_name_range(name));
                for arg in terms.filter(|n| n.kind() == "variable_expr") {
                    let end = arg.end_position();
                    non_call_ends.insert((end.row + 1, end.column + 1));
                }
            }
            continue;
        }
        if block.kind() == "record_expr" {
            if block.has_error() {
                callees.extend(
                    frigg_scip_roc::legacy_field_callees(block, source).map(call_name_range),
                );
            } else if let Some(head) = frigg_scip_roc::legacy_record_argument(block, source) {
                callees.insert(roc_callee_range(block, head));
            }
            continue;
        }
        if block.kind() == "operator_as_function_expr" {
            if let Some(names) = frigg_scip_roc::legacy_list_callees(block, None, source) {
                callees.extend(names.into_iter().map(call_name_range));
            }
            continue;
        }
        if block.kind() == "if_expr" {
            let mut spend = |n| {
                let available = remaining >= n;
                remaining = remaining.saturating_sub(n);
                available
            };
            if let Some((open, span)) =
                frigg_scip_roc::legacy_nested_callee(source, block, &mut spend)
            {
                callees.insert(roc_callee_range(open, span));
            } else if let Some((error, args)) =
                frigg_scip_roc::legacy_tuple_arguments(source, block, spend)
            {
                let start = error.start_position();
                let base = error.start_byte() - start.column;
                non_call_ends.extend(
                    args.into_iter()
                        .map(|(_, end)| (start.row + 1, end as usize - base + 1)),
                );
            }
            continue;
        }
        if block.kind() == "variable_expr" {
            if let Some(name) = frigg_scip_roc::legacy_grouped_callee(block, source) {
                callees.insert(call_name_range(name));
                continue;
            }
            let start = block.start_byte();
            let prefix = &source[start - block.start_position().column..start];
            // Recovery can leave just the callee in an arm or guard, with its
            // argument in a sibling error or in the slot for `then`.
            let backpass = crate::languages::legacy_roc_backpass(prefix);
            let branch = prefix.trim_end().ends_with("->")
                && block
                    .parent()
                    .and_then(|body| body.parent())
                    .is_some_and(|arm| {
                        arm.kind() == "match_branch"
                            && arm
                                .child_by_field_name("expr")
                                .is_some_and(|expr| expr.byte_range() == block.byte_range())
                    });
            // Recovery can split at `f` in `pattern if condition -> f x`
            // or `if g y == f x then`, leaving the argument outside the node.
            let guarded = block.parent().is_some_and(|expr| {
                if expr.kind() != "bin_op_expr"
                    || expr.has_error()
                    || expr.end_byte() != block.end_byte()
                {
                    return false;
                }
                let before = source[expr.start_byte()..start].trim_end();
                match expr.field_name() {
                    Some("guard") => before.ends_with("->"),
                    Some("then") => before.ends_with("==") || before.ends_with("!="),
                    _ => false,
                }
            });
            let conditional = block.field_name() == Some("guard")
                && block.parent().is_some_and(|node| node.kind() == "if_expr")
                || prefix.trim().is_empty()
                    && block
                        .parent()
                        .is_some_and(|node| matches!(node.kind(), "then" | "else"));
            // The first local can be split at `=` even when its pattern is a single name.
            let initializer = prefix.trim_end().strip_suffix('=').is_some_and(|left| {
                let pattern = left.trim();
                pattern.starts_with('(') && pattern.ends_with(')')
                    || left.starts_with([' ', '\t'])
                        && pattern.starts_with(char::is_lowercase)
                        && pattern
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b == b'_')
            });
            if !(backpass || branch || guarded || conditional || initializer) || block.has_error() {
                continue;
            }
            let Some(name) = block.named_children().find(|n| n.kind() == "identifier") else {
                continue;
            };
            let tail = &source[block.end_byte()..];
            let arg = tail.trim_start_matches([' ', '\t']);
            if tail.len() > arg.len()
                && (arg.starts_with(char::is_alphanumeric)
                    || arg.starts_with(['"', '(', '{', '[', '\\', '@']))
                && !matches!(
                    arg.split_whitespace().next(),
                    Some("is" | "then" | "else" | "and" | "or")
                )
            {
                callees.insert(call_name_range(name));
            } else if backpass {
                uncertain.insert(call_name_range(name));
            }
            continue;
        }
        if block.kind() == "match_branch" {
            if let Some(name) = frigg_scip_roc::legacy_branch_callee(block, source)
                .or_else(|| frigg_scip_roc::legacy_callback_callee(block, source))
            {
                callees.insert(call_name_range(name));
            }
            continue;
        }
        if block.is_error()
            && let Some(name) = frigg_scip_roc::legacy_parenthesized_callee(block, source)
        {
            callees.insert(call_name_range(name));
            continue;
        }
        if block.kind() == "bin_op_expr" {
            if !block.has_error() {
                continue;
            }
            if let Some(name) = frigg_scip_roc::legacy_callback_callee(block, source) {
                callees.insert(call_name_range(name));
            }
        }
        let mut parts = block.named_children().peekable();
        // `when Mod.f x is` and `v = Mod.f x (\y -> ...)` can leave the
        // arguments in one error node. Only the expression head is a callee.
        if matches!(block.kind(), "match_expr" | "bin_op_expr") {
            parts.next_if(|node| node.kind() == "match");
            let (Some(value), Some(args)) = (parts.next(), parts.next()) else {
                continue;
            };
            if value.kind() != "variable_expr"
                || value.has_error()
                || !value.named_children().any(|n| n.kind() == "module")
            {
                continue;
            }
            let Some(name) = value.named_children().find(|n| n.kind() == "identifier") else {
                continue;
            };
            // In `content: Pages.render { ... }` recovery inserts a missing
            // operator between the field's value and its record argument.
            let argument = if args.kind() == "operator"
                && args.byte_range().is_empty()
                && let Some(record) = parts.next().filter(|node| record_argument(*node))
                && block.parent().is_some_and(|body| {
                    body.kind() == "expr_body"
                        && body.start_byte() == value.start_byte()
                        && body
                            .parent()
                            .is_some_and(|field| field.kind() == "record_field_expr")
                }) {
                record
            } else if args.is_error()
                && let Some(first) = source[args.byte_range()].split_whitespace().next()
                && first.starts_with(char::is_lowercase)
                && !matches!(first, "is" | "then" | "else")
                && first
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'_')
                && match block.kind() {
                    "match_expr" => source[block.start_byte()..value.start_byte()].trim() == "when",
                    _ => {
                        block
                            .parent()
                            .is_some_and(|body| body.kind() == "expr_body")
                            && source[..value.start_byte()].split_whitespace().next_back()
                                == Some("=")
                    }
                }
            {
                args
            } else {
                continue;
            };
            if value.end_byte() < argument.start_byte()
                && source[value.end_byte()..argument.start_byte()]
                    .bytes()
                    .all(|b| matches!(b, b' ' | b'\t'))
            {
                callees.insert(call_name_range(name));
            }
            continue;
        }
        let mut previous = None;
        while let Some(part) = parts.next() {
            let preceding = previous.replace(part);
            // In `Err e -> next = Queue.add q x` the arrow can take `next`,
            // leaving a lone `=`. Later bindings keep their initializer but
            // still leave the arguments as siblings of the declaration.
            let initializer = if part.kind() == "value_declaration" && !part.has_error() {
                part.child_by_field_name("body")
                    .and_then(|body| body.named_children().next())
            } else if part.is_error() && &source[part.byte_range()] == "=" {
                parts.next_if(|rhs| rhs.kind() == "variable_expr")
            } else {
                None
            };
            let expr = initializer.unwrap_or(part);
            let value = if expr.kind() == "bin_op_expr" {
                let Some(last) = expr.named_children().last() else {
                    continue;
                };
                last
            } else {
                expr
            };
            if value.kind() != "variable_expr" || value.has_error() {
                continue;
            }
            let qualified = value.named_children().any(|n| n.kind() == "module");
            if initializer.is_some() && !qualified {
                continue;
            }
            let Some(name) = value.named_children().find(|n| n.kind() == "identifier") else {
                continue;
            };
            let before = source[..value.start_byte()].trim_end();
            // A pipe already supplies the first argument.
            if qualified
                && expr.kind() == "bin_op_expr"
                && !expr.has_error()
                && before.ends_with("|>")
            {
                callees.insert(call_name_range(name));
                continue;
            }
            let argument = if block.is_error() && before.ends_with('(') {
                // In `(f x y)` the error can span `f x` with only `f` as a child.
                let tail = &source[value.end_byte()..block.end_byte()];
                let arg = tail.trim_start_matches([' ', '\t']);
                if tail.len() == arg.len()
                    || !arg.starts_with(char::is_lowercase)
                    || !arg.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
                {
                    continue;
                }
                arg
            } else {
                let Some(arg) = parts.peek() else { continue };
                let gap = &source[value.end_byte()..arg.start_byte()];
                // A flattened block can end in `f x y` after a local binding.
                // Its argument siblings cannot start another application.
                let result = block.kind() == "body_expression"
                    && part == value
                    && value.start_position().column > 0
                    && preceding.is_some_and(|binding| {
                        binding.kind() == "value_declaration"
                            && binding.start_position().column == value.start_position().column
                            && binding.end_position().row < value.start_position().row
                            && source[binding.end_byte()..value.start_byte()]
                                .trim()
                                .is_empty()
                    });
                if gap.is_empty()
                    || !gap.bytes().all(|b| matches!(b, b' ' | b'\t'))
                    || !matches!(arg.kind(), "variable_expr" | "body_expression")
                    || !(initializer == Some(value)
                        || result
                        || before.ends_with("->")
                        || before.split_whitespace().next_back() == Some("when"))
                {
                    continue;
                }
                &source[arg.byte_range()]
            };
            if !matches!(argument, "is" | "then" | "else") {
                callees.insert(call_name_range(name));
            }
        }
    }
    callees.extend(frigg_scip_roc::legacy_predicate_callees(root, source).map(call_name_range));
    let mut parts = root
        .named_children()
        .skip_while(|part| part.kind() != "value_declaration")
        .peekable();
    while let Some(part) = parts.next() {
        let body = part.child_by_field_name("body").unwrap_or(part);
        if body.kind() != "expr_body" {
            continue;
        }
        let Some(mut value) = body.named_children().next() else {
            continue;
        };
        if value.kind() == "bin_op_expr" {
            let Some(last) = value.named_children().last() else {
                continue;
            };
            value = last;
        }
        if value.kind() != "variable_expr" || value.has_error() {
            continue;
        }
        let Some(name) = value.named_children().find(|n| n.kind() == "identifier") else {
            continue;
        };
        let before = source[..value.start_byte()].trim_end();
        if before.ends_with("|>") {
            callees.insert(call_name_range(name));
            continue;
        }
        if let Some(&arg) = parts.peek()
            && arg.has_error()
            && source[arg.byte_range()].starts_with('[')
            && let Some(names) = frigg_scip_roc::legacy_list_callees(arg, Some(part), source)
        {
            callees.extend(names.into_iter().map(call_name_range));
            continue;
        }
        let Some(arg) = parts.peek().filter(|arg| arg.kind() == "expr_body") else {
            continue;
        };
        let space = &source[value.end_byte()..arg.start_byte()];
        if space.is_empty()
            || !space.trim().is_empty()
            || matches!(
                &source[value.byte_range()],
                "when" | "if" | "is" | "then" | "else"
            )
            || matches!(&source[arg.byte_range()], "is" | "then" | "else")
        {
            continue;
        }
        // In `finish (build x y)`, the recovered inner call also proves that
        // the expression at the start of the line has an argument. After
        // `then`, a closed group suffices even if its inner call was lost.
        let head = arg.named_children().next();
        let nested = head.is_some_and(|node| {
            node.kind() == "parenthesized_expr"
                && (node.named_children().next().is_some_and(|error| {
                    frigg_scip_roc::legacy_parenthesized_callee(error, source).is_some()
                }) || before.split_whitespace().next_back() == Some("then")
                    && node.start_position().row == node.end_position().row
                    && source[node.byte_range()].ends_with(')'))
        });
        if space.contains('\n') {
            // In `result = parse` the argument must be indented relative to
            // the binding, not the position of `parse` after the equals sign.
            let line =
                &source[value.start_byte() - value.start_position().column..value.start_byte()];
            let prefix = line.trim_start_matches([' ', '\t']);
            let binding = prefix.trim_end().strip_suffix('=').map(str::trim_end);
            if binding.is_some_and(|name| {
                name.starts_with(char::is_lowercase)
                    && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
            }) && arg.start_position().column > line.len() - prefix.len()
                && arg.start_position().row == value.end_position().row + 1
                && !arg.has_error()
                && head.is_some_and(|node| {
                    node.kind() == "const" && node.byte_range() == arg.byte_range()
                })
            {
                callees.insert(call_name_range(name));
            } else if arg.start_position().column > value.start_position().column {
                uncertain.insert(call_name_range(name));
            }
        } else if (!arg.has_error()
            || nested
            || head.is_some_and(|head| {
                record_argument(head)
                    || head.kind() == "bin_op_expr"
                        && head.named_children().next().is_some_and(record_argument)
            }))
            && (before.ends_with("->")
                || part.kind() == "value_declaration" && value.parent() == Some(body)
                // The last expression of a legacy lambda can become two file
                // siblings. Only the line head in `f x`, never `f` in `pass f x`.
                || part == body
                    && body.byte_range() == value.byte_range()
                    && value.start_position().column > 0
                    && source[value.start_byte() - value.start_position().column..value.start_byte()]
                        .trim().is_empty()
                    && (nested || head.is_some_and(|node| {
                        // In `f x` followed by `|> g`, the parser can put `x`
                        // in the pipeline and leave `f` in its own expression.
                        let mut parts = node.named_children();
                        node.kind() == "variable_expr"
                            || node.kind() == "bin_op_expr"
                                && parts.next().is_some_and(|arg| arg.kind() == "variable_expr")
                                && parts.next().is_some_and(|op| &source[op.byte_range()] == "|>")
                    })))
        {
            callees.insert(call_name_range(name));
        } else {
            uncertain.insert(call_name_range(name));
        }
    }
}

/// Identify a record builder or parenthesized callee without treating arguments
/// as callees: `(f)(x)` invokes `f`, whereas `g(f)(x)` invokes the result of `g`.
pub(super) fn roc_indirect_callee(node: frigg_syntax::Node<'_>) -> Option<frigg_syntax::Node<'_>> {
    let mut callee = match node.kind() {
        "record_expr" => node.child_by_field_name("builder")?,
        "function_call_pnc_expr" => {
            let caller = node.child_by_field_name("caller")?;
            if caller.kind() != "parenthesized_expr" || caller.has_error() {
                return None;
            }
            caller
        }
        _ => return None,
    };
    while matches!(callee.kind(), "parenthesized_expr" | "expr_body") {
        callee = callee.named_children().find(|part| !part.is_extra())?;
    }
    if !matches!(callee.kind(), "field_access_expr" | "variable_expr") {
        return None;
    }
    callee
        .named_children()
        .find(|part| part.kind() == "identifier")
}
