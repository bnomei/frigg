/**
 * Tree-sitter grammar for the Blood language.
 *
 * Mirrors the compiler's canonical syntax (compiler/syntax/parse_token_kinds.blood
 * and compiler/syntax/parse_*.blood).
 *
 * Blood treats newlines as statement separators; whitespace (including newlines)
 * stays in `extras`, while `src/scanner.c` enforces the compiler's line-break
 * guards for postfix `[`, `(`, closure-header `{`, and `.Variant`/`.{`
 * (matching `parse/expr.blood`). Other line-leading `-`, `|`, and `{` remain lenient.
 *
 * Comments are `//` (line) and `///` (doc) to end of line; block comments do not exist.
 *
 * @license MIT
 *
 * Changed for Frigg, from `editors/tree-sitter/grammar.js` of Blood at a063899: it reads strings with a
 * tag, `catch` after a block or an operator chain, `${` in the names of tests, the fields in conditions
 * such as `if a is B { c } && d`, and lines after `return`, `break` or before a `-` as Blood 0.0.25 does.
 * The scanner tells the `.` of a path from the one of a `member_expr`, and the `{` of fields from the one
 * of a block, so that the parser seldom has to follow both.
 * After an edit, run `crates/grammars/update.sh blood`.
 */

const PREC = {
  PREFIX: 0,
  ASSIGN: 1,
  CLAUSE: 2,
  RANGE: 3,
  NULLISH: 4,
  OR: 5,
  AND: 6,
  IS: 7,
  EQUAL: 8,
  COMPARE: 9,
  BITOR: 10,
  XOR: 11,
  BITAND: 12,
  SHIFT: 13,
  PLUS: 14,
  TIMES: 15,
  UNARY: 16,
  CAST: 17,
  POSTFIX: 18,
};

// 12 WIRE_SCALARS (compiler/codec/codec_type_derive.blood) plus prelude `str`.
// TypeHead builtins (`simd`, `buf`) are matched in queries/highlights.scm.
const SCALARS = [
  'bool', 'str',
  'u8', 'u16', 'u32', 'u64',
  'i8', 'i16', 'i32', 'i64',
  'f16', 'f32', 'f64',
];

// Contextual words excluded from starting a `view T` operand (`view_type_start`
// in `compiler/syntax/parse/expr/type_args.blood`).
const VIEW_EXCLUDED_WORDS = [
  'is', 'as', 'in', 'where', 'from', 'needs', 'fails', 'catch',
];

const CONTEXT_WORDS = [
  'pub', 'prop', 'default', 'bundle', 'shareable',
  'extern', 'service', 'layer', 'trait', 'impl', 'type', 'linear',
  'defer', 'errdefer', 'view', 'dyn',
  'assert', 'fail', 'try', 'provide',
];

const FORK_CONTEXT_WORDS = [
  'scope', 'fork', 'all', 'race', 'race_ok', 'with_timeout', 'quote',
];

// A `{` after an expression opens the fields of a `construct_expr` or a block. The scanner looks at what
// follows. It says `_record_lbrace` for fields, `{` for a block, and `_open_lbrace` where it could not
// tell, as in `{ a }`, and the parser follows both.
const recordBrace = $ => alias(choice($._record_lbrace, $._open_lbrace), '{');
const blockBrace = $ => choice('{', alias($._open_lbrace, '{'));
// `_header_lbrace` tells the scanner a brace could belong to the enclosing header.
const headerBrace = $ => choice(blockBrace($), alias(choice($._no_nl_closure_lbrace, $._header_lbrace), '{'));
// For what follows a word that is also a name, as `provide { a, b }`.
const anyBrace = $ => choice('{', recordBrace($));

const BLOCK_STRING = /"""([^"]|"[^"]|""[^"])*"""/;

module.exports = grammar({
  name: 'blood',

  word: $ => $.identifier,

  extras: $ => [
    $.doc_comment,
    $.line_comment,
    /[\s\uFEFF\u2060\u200B]/,
  ],

  // Scanned in src/scanner.c: plain and raw string tokens, line-break guards
  // for `[`, `(`, closure-header `{`, `.`, `view`, and standalone `applied_expr`
  // closers, plus contextual-keyword and error-recovery sentinels.
  externals: $ => [
    $.string_content,
    $.raw_string,
    $._no_nl_lbracket,
    $._no_nl_lparen,
    $._no_nl_closure_lbrace,
    $._member_dot,
    $._path_dot,
    $._open_dot,
    $._record_lbrace,
    $._open_lbrace,
    $._view_eol,
    $._applied_end,
    $._applied_lbrace,
    $._type_arg_nl,
    // Where a line break or the next token decides, so that the parser has nothing to follow twice.
    $._line_minus,
    $._assert_name,
    $._return_eol,
    $._break_eol,
    $._no_postfix_open,
    $._no_postfix_brace,
    $._no_detached_dot,
    $._no_member_dot,
    $._header_lbrace,
    $._error_sentinel,
  ],

  conflicts: $ => [
    [$.closure_type_parameter, $.tuple_type],
    [$.primary, $.construct_expr],
    [$.primary, $.call_block_expr],
    [$.path],
    [$._postfix, $.call_block_expr],
    [$._view_atom_type, $.view_type, $._binder, $._ident],
    [$._postfix, $.construct_expr],
    // The `<` fork: after a postfix expression, `<` can start a binary
    // comparison or type arguments (generic call / applied member / construct
    // head). `prec.dynamic(1)` on `type_arguments` breaks ties only when both
    // parses complete (e.g. `a<b>(c)` vs `(a<b)>(c)`), scaling as `k + 1` vs `k`
    // for `k` nested generic arguments.
    [$._expr, $.generic_call_expr, $.applied_member_expr, $.applied_head, $.applied_expr],
    [$.applied_head, $.applied_expr],
    [$._postfix, $._call_closure_expr],
    // `[x for y in z]`: the element comma is optional, so `for` can continue
    // the list or start the comprehension clause.
    [$.list_expr, $.comprehension],
    [$.scope_expr, $._ident],
    [$.fork_expr, $._ident],
    [$.all_expr, $._ident],
    [$.race_expr, $._ident],
    [$.with_timeout_expr, $._ident],
    // Additional contextual words allowed in `_ident` (compiler/syntax/parse_words.blood).
    [$.view_type, $._binder, $._ident],
    [$.path_segment, $.block_params],
    [$.quote_open, $._ident],
    [$._view_atom_type, $.view_type],
    [$._closure_return],
    [$._closure_return_nfa],
    [$.pipe_closure_type],
    [$._pipe_closure_type_nfa],
  ],

  rules: {
    // =====================================================================
    // Source and items
    // =====================================================================

    source_file: $ => seq(
      optional($.shebang),
      choice($.manifest_item, repeat($._item)),
    ),

    manifest_item: $ => seq(
      choice('Package', 'Workspace'),
      '{',
      repeat(seq($.field_initializer, optional(','))),
      '}',
    ),

    shebang: _ => token(/#![^\n]*/),

    _item: $ => choice(
      $.namespace_item,
      $.fn_item,
      $.struct_item,
      $.enum_item,
      $.const_item,
      $.type_item,
      $.test_item,
      $.service_item,
      $.layer_item,
      $.bundle_item,
      $.trait_item,
      $.impl_item,
    ),

    visibility: _ => choice('pub', 'priv'),

    _item_attrs: $ => repeat1(choice($.attribute, $.pin)),

    _item_head: $ => choice(
      $.visibility,
      seq($._item_attrs, optional($.visibility)),
    ),

    _named_tparams: $ => seq(field('name', $._bare_path), optional($.type_parameters)),

    _type_ann: $ => seq(':', field('type', $._type)),

    namespace_item: $ => seq('namespace', $._bare_path, optional(';')),

    fn_item: $ => seq(
      optional($._item_head),
      $._fn_decl,
      optional($._fn_body),
    ),

    _fn_decl: $ => seq(
      'fn',
      $._fn_header,
      repeat($._clause),
    ),

    _fn_header: $ => seq(
      $._named_tparams,
      field('parameters', $.parameters),
      optional(seq('->', field('return', $._type))),
    ),

    _fn_body: $ => choice(
      field('body', alias($._header_block, $.block)),
      seq('=', field('body', choice($._expr, $.attribute)), optional(';')),
      ';',
    ),

    _clause: $ => choice(
      $.needs_clause,
      $.fails_clause,
      $.where_clause,
      $.requires_clause,
      $.ensures_clause,
      $.from_clause,
    ),

    // `from s`, `from a, b`, `from {}` or `from { a, b }` after a return type.
    from_clause: $ => seq(
      'from',
      choice(
        $.brace_list,
        seq($._name, repeat(seq(',', $._name))),
      ),
    ),

    _closure_from_clause: $ => seq('from', $.brace_list),
    needs_clause: $ => seq('needs', $.brace_list),
    fails_clause: $ => choice(seq('fails', $.brace_list), seq('fails', $.path)),
    where_clause: $ => prec.right(seq('where', repeat1(seq($.type_parameter, optional(','))))),
    requires_clause: $ => prec.right(PREC.CLAUSE, seq('requires', $._expr)),
    ensures_clause: $ => prec.right(PREC.CLAUSE, seq('ensures', $._expr)),

    brace_list: $ => seq('{', repeat(seq($._bare_path, optional(','))), '}'),

    parameters: $ => seq('(', repeat(seq($.parameter, optional(','))), ')'),

    parameter: $ => seq(
      // `...` marks a C-variadic boundary in an extern service op.
      optional('...'),
      repeat($.attribute),
      optional($._binder),
      field('name', $._name),
      $._type_ann,
      optional(seq('=', field('default', $._expr))),
    ),

    struct_item: $ => seq(
      optional($._item_head),
      optional('linear'),
      'struct',
      $._named_tparams,
      $._field_block,
    ),

    _field_block: $ => seq('{', repeat(seq($.field, optional(','))), '}'),

    field: $ => seq(
      optional($._attr_vis),
      field('name', $._name),
      $._type_ann,
      optional(seq('=', field('default', $._expr))),
    ),

    _attr_vis: $ => prec.right(choice(
      $.visibility,
      seq(repeat1($.attribute), optional($.visibility)),
    )),

    enum_item: $ => seq(
      optional($._item_head),
      optional('linear'),
      $._enum_decl,
    ),

    _enum_decl: $ => seq(
      'enum',
      $._named_tparams,
      '{',
      repeat(seq($.variant, optional(','))),
      '}',
    ),

    variant: $ => seq(
      optional($._attr_vis),
      field('name', $._name),
      optional($._variant_body),
    ),

    _variant_body: $ => choice(
      $._field_block,
      seq('(', repeat1(seq($._type, optional(','))), ')'),
    ),

    const_item: $ => seq(
      optional($._item_head),
      $._const_decl,
    ),

    _const_decl: $ => seq(
      'const',
      field('name', $._bare_path),
      $._type_ann,
      '=',
      field('value', choice($._expr, $.attribute)),
      optional(';'),
    ),

    type_item: $ => seq(
      optional($._item_head),
      'type',
      $._named_tparams,
      $._type_item_rhs,
    ),

    _type_item_rhs: $ => seq(
      '=',
      field('value', $._type),
      optional(seq('where', $._expr)),
      optional(';'),
    ),

    test_item: $ => seq(
      optional($._item_head),
      choice(
        seq('test', field('name', alias($._test_name, $.string)), optional($.parameters)),
        seq('prop', field('name', alias($._test_name, $.string)), optional($.parameters), optional(seq('where', field('guard', $._expr)))),
      ),
      optional(seq('provide', $._provide_list)),
      field('body', alias($._header_block, $.block)),
    ),

    service_item: $ => seq(
      optional($._item_head),
      optional('shareable'),
      optional('extern'),
      $._service_decl,
    ),

    _service_decl: $ => seq(
      'service',
      $._named_tparams,
      optional(seq('default', field('default', $.type_path))),
      '{',
      repeat($._member),
      '}',
    ),

    bundle_item: $ => seq(
      optional($._item_head),
      'bundle',
      field('name', $._bare_path),
      '=',
      field('items', $.brace_list),
      optional(';'),
    ),

    layer_item: $ => seq(
      optional($._item_head),
      'layer',
      field('name', $._bare_path),
      $._layer_rhs,
    ),

    _layer_rhs: $ => choice(
      seq(optional($.parameters), ':', $._layer_services, $._layer_body),
      seq('=', field('bundle', $.brace_list), optional(';')),
    ),

    _layer_services: $ => seq(
      field('service', $.type_path),
      repeat(seq(',', field('service', $.type_path))),
      optional($.needs_clause),
      optional($.fails_clause),
    ),

    _layer_body: $ => seq(
      '{',
      repeat(choice($._member, $.defer_statement, seq('..', optional(',')))),
      '}',
    ),

    trait_item: $ => seq(
      optional($._item_head),
      'trait',
      $._named_tparams,
      $._trait_body,
    ),

    impl_item: $ => seq(
      optional($._item_head),
      'impl',
      optional($.type_parameters),
      field('trait', $.type_path),
      'for',
      field('type', $._type),
      choice($._trait_body, ';'),
    ),

    _trait_body: $ => seq('{', repeat(choice($.fn_item, $.const_item)), '}'),

    _member: $ => choice($.fn_item, $.const_item, $.let_member),

    let_member: $ => seq(
      'let',
      field('name', $._name),
      optional($._type_ann),
      $._eq_expr,
    ),

    _eq_expr: $ => seq('=', field('value', $._expr), optional(';')),

    type_parameters: $ => seq(
      '<',
      repeat(seq($.type_parameter, optional(','))),
      '>',
    ),

    type_parameter: $ => prec.right(seq(
      field('name', $._name),
      optional(seq(':', repeat1(seq(optional('?'), $._type, optional('+'))))),
    )),

    // =====================================================================
    // Types
    // =====================================================================

    _type: $ => choice(
      $.type_path,
      $.scalar_type,
      $.self_type,
      $.view_type,
      $.dyn_type,
      $.closure_type,
      $.single_closure_type,
      $.pipe_closure_type,
      $.fn_type,
      $.tuple_type,
      $.slice_type,
      $.array_type,
      $.dollar_hole,
    ),

    scalar_type: _ => choice(...SCALARS),

    self_type: _ => 'Self',

    // Mirrors `parse/type.blood:190-255`: `view <atom> -> B` binds as
    // `(view <atom>) -> B`, while explicit callable heads (`view fn(A) -> B`,
    // `view |A| -> B`, `view ||`, `view (mut A) -> B`) stay inside `view`.
    // The `*_nfa` variants suppress unenclosed trailing `=>` in brace-closure
    // parameter and return types while enclosed `(...)`/`[...]`/`<...>` stay on `_type`.
    _type_non_tuple_atom: $ => choice(
      $.type_path,
      $.scalar_type,
      $.self_type,
      $.dyn_type,
      $.slice_type,
      $.array_type,
      $.dollar_hole,
    ),

    _type_atom_base: $ => choice(
      $._type_non_tuple_atom,
      $.tuple_type,
    ),

    // Same as `_type_non_tuple_atom`, except the leading unescaped segment of a
    // `type_path` excludes the 8 clause words rejected by `view_type_start`
    // (`compiler/syntax/parse/expr/type_args.blood`).
    _view_non_tuple_atom: $ => choice(
      alias($._view_type_path, $.type_path),
      $.scalar_type,
      $.self_type,
      $.dyn_type,
      $.slice_type,
      $.array_type,
      $.dollar_hole,
    ),

    _view_atom_type: $ => prec.right(seq('view', choice(
      $._view_non_tuple_atom,
      alias($._view_atom_type, $.view_type),
    ))),

    view_type: $ => prec.right(seq('view', choice(
      $._view_non_tuple_atom,
      $.tuple_type,
      $.view_type,
      $.closure_type,
      $.pipe_closure_type,
      $.fn_type,
    ))),

    _view_type_nfa: $ => prec.right(seq('view', choice(
      $._view_non_tuple_atom,
      $.tuple_type,
      alias($._view_type_nfa, $.view_type),
      alias($._closure_type_nfa, $.closure_type),
      alias($._pipe_closure_type_nfa, $.pipe_closure_type),
      alias($._fn_type_nfa, $.fn_type),
    ))),

    dyn_type: $ => seq('dyn', $.type_path),

    _type_nfa: $ => choice(
      $._type_atom_base,
      alias($._view_type_nfa, $.view_type),
      alias($._closure_type_nfa, $.closure_type),
      alias($._single_closure_type_nfa, $.single_closure_type),
      alias($._pipe_closure_type_nfa, $.pipe_closure_type),
      alias($._fn_type_nfa, $.fn_type),
    ),

    closure_type: $ => prec.right(1, seq(
      '(',
      repeat(seq($.closure_type_parameter, optional(','))),
      ')',
      $._closure_arrow_return,
    )),

    _closure_type_nfa: $ => prec.right(1, seq(
      '(',
      repeat(seq($.closure_type_parameter, optional(','))),
      ')',
      '->',
      $._closure_return_nfa,
    )),

    _closure_arrow_return: $ => prec.right(seq(
      choice('->', '=>'),
      $._closure_return,
    )),

    single_closure_type: $ => prec.right(1, seq(
      field('parameter', choice(
        $.type_path,
        $.scalar_type,
        $.self_type,
        $.dyn_type,
        $.slice_type,
        $.array_type,
        $.dollar_hole,
        alias($._view_atom_type, $.view_type),
      )),
      '->',
      $._closure_return,
    )),

    _single_closure_type_nfa: $ => prec.right(1, seq(
      field('parameter', choice(
        $.type_path,
        $.scalar_type,
        $.self_type,
        $.dyn_type,
        $.slice_type,
        $.array_type,
        $.dollar_hole,
        alias($._view_atom_type, $.view_type),
      )),
      '->',
      $._closure_return_nfa,
    )),

    pipe_closure_type: $ => choice(
      prec.right(seq(
        $._pipe_type_params,
        '->',
        $._closure_return,
      )),
      // Negative dynamic precedence so `a < b || c > (d)` and `a < b || c > .d`
      // keep `binary_expr` (0) over `generic_call_expr` / `applied_head`
      // (1 + -3 = -2) and `applied_member_expr` (2 + -3 = -1) when both parse.
      prec.dynamic(-3, seq(
        $._pipe_type_params,
        optional(alias($._closure_from_clause, $.from_clause)),
        optional($.fails_clause),
      )),
    ),

    _pipe_closure_type_nfa: $ => choice(
      prec.right(seq(
        $._pipe_type_params,
        '->',
        $._closure_return_nfa,
      )),
      prec.dynamic(-3, seq(
        $._pipe_type_params,
        optional(alias($._closure_from_clause, $.from_clause)),
        optional($.fails_clause),
      )),
    ),

    _pipe_type_params: $ => prec.left(choice(
      seq('|', repeat(seq($.closure_type_parameter, optional(','))), '|'),
      '||',
    )),

    _closure_return: $ => seq(
      field('return', $._type),
      optional(alias($._closure_from_clause, $.from_clause)),
      optional($.fails_clause),
    ),

    _closure_return_nfa: $ => seq(
      field('return', $._type_nfa),
      optional(alias($._closure_from_clause, $.from_clause)),
      optional($.fails_clause),
    ),

    closure_type_parameter: $ => seq(
      optional($._binder),
      optional(seq(field('name', $._name), ':')),
      field('type', $._type),
    ),

    fn_type: $ => prec.right(seq(
      'fn',
      $._paren_types,
      optional(seq('->', field('return', $._type))),
    )),

    _fn_type_nfa: $ => prec.right(seq(
      'fn',
      $._paren_types,
      optional(seq('->', field('return', $._type_nfa))),
    )),

    _paren_types: $ => seq(
      '(',
      repeat(seq($._type, optional(','))),
      ')',
    ),

    tuple_type: $ => seq(
      '(',
      repeat(seq($._type, optional(','))),
      ')',
    ),

    slice_type: $ => seq('[', $._type, ']'),

    array_type: $ => seq('[', $._type, ';', $._expr, ']'),

    // =====================================================================
    // Expressions
    // =====================================================================

    _expr: $ => choice(
      $.assignment_expr,
      $.binary_expr,
      $.unary_expr,
      $.cast_expr,
      $.catch_expr,
      $._postfix,
      $.applied_expr,
      alias($._call_closure_expr, $.call_block_expr),
      $.if_expr,
      $.match_expr,
      $.loop_expr,
      $.while_expr,
      $.for_expr,
      $.try_expr,
      $.try_result_expr,
      $.quote_expr,
      $.assert_expr,
      $.fail_expr,
      $.return_expr,
      $.break_expr,
      $.continue_expr,
      $.closure,
      $.block,
    ),

    assignment_expr: $ => prec.right(PREC.ASSIGN, seq(
      field('left', $._expr),
      choice('=', '+=', '-=', '*=', '/=', '%=', '&=', '|=', '^=', '<<=', '>>='),
      field('right', $._expr),
    )),

    binary_expr: $ => {
      const table = [
        ['..=', PREC.RANGE],
        ['..', PREC.RANGE],
        ['??', PREC.NULLISH],
        ['||', PREC.OR],
        ['&&', PREC.AND],
        ['is', PREC.IS],
        ['==', PREC.EQUAL],
        ['!=', PREC.EQUAL],
        ['<', PREC.COMPARE],
        ['<=', PREC.COMPARE],
        ['>', PREC.COMPARE],
        ['>=', PREC.COMPARE],
        ['|', PREC.BITOR],
        ['^', PREC.XOR],
        ['&', PREC.BITAND],
        ['<<', PREC.SHIFT],
        ['>>', PREC.SHIFT],
        ['+', PREC.PLUS],
        ['-', PREC.PLUS],
        ['*', PREC.TIMES],
        ['/', PREC.TIMES],
        ['%', PREC.TIMES],
      ];
      return choice(
        ...table.map(([operator, precedence]) =>
          prec.left(precedence, seq(field('left', $._expr), operator, field('right', $._expr)))
        ),
      );
    },

    unary_expr: $ => prec(PREC.UNARY, seq(choice('!', '-', alias($._line_minus, '-'), '~', 'move'), $._expr)),

    cast_expr: $ => prec.left(PREC.CAST, seq($._expr, 'as', $._type)),

    // The value is all that a chain of binary operators reads (`expr_catch_suffix` in
    // `compiler/syntax/parse/expr.blood`), and `??` does not belong to it.
    catch_expr: $ => prec.left(PREC.OR, seq(
      field('value', $._expr),
      $._catch_block,
    )),

    _catch_block: $ => seq(
      'catch',
      anyBrace($),
      repeat(seq($.catch_arm, optional(','))),
      '}',
    ),

    _postfix: $ => choice(
      $.primary,
      $.tagged_string,
      $.construct_expr,
      $.call_block_expr,
      $.provide_expr,
      $.scope_expr,
      $.fork_expr,
      $.all_expr,
      $.race_expr,
      $.with_timeout_expr,
      $.call_expr,
      $.generic_call_expr,
      $.applied_member_expr,
      $.member_expr,
      $.index_expr,
      $.question_expr,
    ),

    call_expr: $ => prec.left(PREC.POSTFIX, seq(
      field('function', $._postfix),
      $._call_arg_list,
    )),

    generic_call_expr: $ => seq(
      field('function', $._postfix),
      optional('::'),
      $.type_arguments,
      $._call_arg_list,
    ),

    _call_arg_list: $ => seq(alias($._no_nl_lparen, '('), repeat(seq($.argument, optional(','))), ')'),

    _arg_list: $ => seq('(', repeat(seq($.argument, optional(','))), ')'),

    // Dynamic precedence 1 (+1 from `type_arguments` = 2) so
    // `Mod<T>.run { x => x }` (2 + -1 = +1) still beats `((Mod < T) > .run)`
    // plus a separate block (0), while an enclosing header block keeps priority
    // (+2 > +1) and `k` nested generics score `k + 2` against `k`.
    applied_member_expr: $ => prec.dynamic(1, seq(
      field('object', $._postfix),
      $.type_arguments,
      alias($._member_dot, '.'),
      field('property', $._member_name),
    )),

    _closure_block: $ => seq(
      alias($._no_nl_closure_lbrace, '{'),
      $._block_tail,
    ),

    // Header-followed blocks (`if`, `while`, `for`, `fn`, `prop`, `scope`, `fork`, `quote`)
    // also accept `NO_NL_CLOSURE_LBRACE` so a closure-shaped body following a
    // condition or clause (e.g. `if x.ok { a => 1 }`) stays attached to its
    // enclosing construct instead of turning into a trailing-closure call.
    _header_block: $ => seq(
      headerBrace($),
      $._block_tail,
    ),

    // Explicit calls (`f(...) { ... }`, `f<T>(...) { ... }`) take any block;
    // trailing typed pipe closures (`f(a) |x: T| ...`) live in `_call_closure_expr`
    // under `_expr` (aliased to `call_block_expr`) so their expression body does
    // not create a postfix cycle.
    // Paren-less calls (`x.with { b => ... }`, `Mod<T>.run { ... }`,
    // `xs.map<T> { ... }`, `f { ... }`, `f<T> { ... }`) require a same-line
    // `{` opening a brace-closure header (matching `parse/expr.blood`).
    // Negative dynamic precedence keeps enclosing header/contextual-head blocks
    // ahead of paren-less calls, and prefers `member_expr` (-1) over `path` (-2)
    // so dotted calls keep the same callee shape as `x.with() { ... }`.
    // `applied_head` is not in `_expr` or `_postfix`, so it cannot steal a
    // header block and stays at 0 to keep its +1 edge over `(f < T) > { ... }`.
    call_block_expr: $ => choice(
      seq(
        field('function', choice($.call_expr, $.generic_call_expr)),
        field('body', alias($._header_block, $.block)),
      ),
      seq(
        field('function', $.applied_head),
        field('body', alias($._closure_block, $.block)),
      ),
      prec.dynamic(-1, seq(
        field('function', choice($.member_expr, $.applied_member_expr)),
        field('body', alias($._closure_block, $.block)),
      )),
      prec.dynamic(-2, seq(
        field('function', $.path),
        field('body', alias($._closure_block, $.block)),
      )),
    ),

    argument: $ => choice(
      $.spread,
      seq(
        optional($._binder),
        optional(seq(field('label', $._name), ':')),
        field('value', $._expr),
      ),
    ),

    _member_name: $ => choice($._name, $.tuple_index, alias($.scalar_type, $.identifier)),

    tuple_index: _ => token(/[0-9]+/),

    member_expr: $ => prec.left(PREC.POSTFIX, seq(
      field('object', $._postfix),
      alias(choice($._member_dot, $._open_dot), '.'),
      field('property', choice($._member_name, $.dollar_hole)),
    )),

    index_expr: $ => prec.left(PREC.POSTFIX, seq(
      field('object', $._postfix),
      alias($._no_nl_lbracket, '['),
      $._index_inner,
      ']',
    )),

    _index_inner: $ => field('index', choice($.spread, seq($._expr, '..'), $._expr)),

    question_expr: $ => prec.left(PREC.POSTFIX, seq($._postfix, '?')),

    primary: $ => choice(
      $.path,
      $.implicit_variant,
      $.self,
      $.self_type,
      $._literal,
      $.dollar_hole,
    ),

    // `a.b` is a path here and a `member_expr` in `a.b(c)`. The scanner looks at what comes after the
    // names, and says with `_path_dot` or `_member_dot` which one it is. With `_open_dot` it could not
    // tell, and the parser follows both.
    path: $ => seq(
      $.path_segment,
      repeat(seq(alias(choice($._path_dot, $._open_dot), '.'), $.path_segment)),
    ),

    path_segment: $ => field('name', choice($._name, alias($.scalar_type, $.identifier))),

    // Only the trailing segment takes type arguments (`parse_type_atom` in
    // `compiler/syntax/parse/type.blood`), so `|v| -> view Option<u64> .None`
    // keeps `.None` as the closure body instead of a dotted type segment.
    type_path: $ => prec.right(seq(
      repeat(seq(alias($._bare_type_segment, $.type_segment), '.')),
      $.type_segment,
    )),

    _view_type_path: $ => prec.right(choice(
      seq(
        alias($._view_bare_type_segment, $.type_segment),
        '.',
        repeat(seq(alias($._bare_type_segment, $.type_segment), '.')),
        $.type_segment,
      ),
      alias($._view_type_segment, $.type_segment),
    )),

    _bare_type_segment: $ => prec(1, $._name),
    _view_bare_type_segment: $ => prec(1, $._view_name),

    type_segment: $ => prec.right(seq($._name, optional($.type_arguments))),
    _view_type_segment: $ => prec.right(seq($._view_name, optional($.type_arguments))),

    _bare_path: $ => seq($._name, repeat(seq('.', $._name))),

    _type_argument: $ => choice($._type, $.number),

    // Dynamic precedence 1 lives on `type_arguments` itself so an outer generic
    // containing `k` nested `type_arguments` sums to `k + 1` and strictly beats
    // a `binary_expr` fork containing `k` `applied_expr` children (`k`).
    // Items require a comma or newline separator (`parse_expr_type_args` in
    // `compiler/syntax/parse/closure.blood`) so same-line expressions such as
    // `foo(x < f<T>(), g<U>(), y > (z))` cannot merge into one type-arg list.
    type_arguments: $ => prec.dynamic(1, seq(
      '<',
      optional(seq(
        $._type_argument,
        repeat(seq(choice(',', $._type_arg_nl), $._type_argument)),
        optional(','),
      )),
      // Dedicated closer token so nested `Vec<Vec<u64>>` lexes as two `>`s.
      alias(token(prec(1, '>')), '>'),
    )),

    implicit_variant: $ => seq('.', $._member_name),

    _literal: $ => choice(
      $.number,
      $.string,
      $.raw_string,
      $.block_string,
      $.bytes_string,
      $.c_string,
      $.char,
      $.boolean,
      $.unit,
      $.list_expr,
      $.repeat_expr,
      $.tuple_expr,
    ),

    unit: $ => seq('(', ')'),

    tuple_expr: $ => seq('(', repeat1(seq($._expr, optional(','))), ')'),

    list_expr: $ => seq(
      '[',
      choice(
        $.comprehension,
        repeat(seq(choice($.spread, $._expr), optional(','))),
      ),
      ']',
    ),

    comprehension: $ => prec.dynamic(1, seq(
      field('item', $._expr),
      $._comp_for,
      $._comp_in,
    )),

    _comp_for: $ => seq(
      'for',
      field('pattern', $._expr),
      optional($._type_ann),
    ),

    _comp_in: $ => seq(
      $._in_kw,
      field('source', $._expr),
      optional(seq(choice('..', '..='), field('end', $._expr))),
      optional(seq('if', field('filter', $._expr))),
    ),

    repeat_expr: $ => seq('[', $._expr, ';', field('count', $._expr), ']'),

    spread: $ => prec.right(seq('..', optional($._expr))),

    applied_head: $ => seq($._postfix, optional('::'), $.type_arguments, optional($._applied_lbrace)),

    // Standalone generic-applied value (e.g. `Option.None<u64>`, `worker<u64>`).
    // Kept out of `_postfix`. `_applied_end` mirrors `type_scan_close_step`
    // (`compiler/syntax/parse/expr/type_args.blood`), inheriting `+1` from
    // `type_arguments` (so `k` nested generics score `k + 1` vs `k`) before
    // `)`, `]`, `}`, `,`, `;`, EOF, or a non-member newline. The
    // `prec.dynamic(-2)` branch (net `k - 1`) is guarded by `_applied_lbrace`
    // for same-line `{` headers (`if f<T> { a }`, `match f<T> { ... }`), so
    // `T<U> { ... }` and `f<T> { x => ... }` (`applied_head`, `k + 1`) win and
    // nested `type_arguments` cannot flip same-line comparisons such as
    // `foo(i < n, a < b, c > d, x < y >> 1)`.
    applied_expr: $ => choice(
      seq(
        field('value', $._postfix),
        $.type_arguments,
        $._applied_end,
      ),
      prec.dynamic(-2, seq(
        field('value', $._postfix),
        $.type_arguments,
        $._applied_lbrace,
      )),
    ),

    construct_expr: $ => seq(
      choice(
        seq('.', anyBrace($)),
        seq(
          choice(
            $.path,
            $.self_type,
            $.implicit_variant,
            $.member_expr,
            $.applied_member_expr,
            $.applied_head,
            $.dollar_hole,
          ),
          recordBrace($),
        ),
      ),
      repeat(seq($.field_initializer, optional(','))),
      '}',
    ),

    field_initializer: $ => choice(
      seq(field('name', $._name), ':', field('value', $._expr)),
      field('name', $._name),
      $.spread,
    ),

    block: $ => seq(blockBrace($), $._block_tail),

    _block_header: $ => choice(
      seq(optional($.block_params), '=>'),
      seq('(', optional($.block_params), ')', '->', field('return', $._type_nfa), '=>'),
    ),

    _block_tail: $ => seq(
      optional($._block_header),
      repeat($.statement),
      '}',
    ),

    block_params: $ => repeat1(seq(
      optional(choice('mut', 'move')),
      field('name', $._name),
      optional(seq(':', field('type', $._type_nfa))),
      optional(','),
    )),

    statement: $ => choice(
      $.let_statement,
      $.defer_statement,
      seq($.spread, optional(';')),
      seq($._expr, optional(';')),
    ),

    // Canonical `let`: a binding is mutable until borrowed.
    // `let assert <pat> = <expr>` traps on mismatch and cannot carry `else`;
    // `let assert = ...` and `let assert: T = ...` stay local bindings named
    // `assert` (`let_assert_marker_follows` in `compiler/syntax/parse/control.blood`).
    let_statement: $ => choice(
      seq(
        'let',
        field('pattern', $._expr),
        optional($._type_ann),
        '=',
        field('value', $._expr),
        optional(seq('else', field('otherwise', $.block))),
        optional(';'),
      ),
      prec.dynamic(2, seq(
        'let',
        'assert',
        field('pattern', choice($._no_postfix_open, $._no_postfix_brace, $._no_member_dot, $._expr)),
        optional($._type_ann),
        '=',
        field('value', $._expr),
        optional(';'),
      )),
    ),

    defer_statement: $ => seq(choice('defer', 'errdefer'), choice($._no_postfix_open, $._no_postfix_brace, $._expr), optional(';')),

    if_expr: $ => prec.right(seq(
      'if',
      field('condition', $._expr),
      field('then', alias($._header_block, $.block)),
      optional(seq('else', choice($.if_expr, field('else', $.block)))),
    )),

    match_expr: $ => seq(
      'match',
      field('value', $._expr),
      headerBrace($),
      repeat(seq($.match_arm, optional(','))),
      '}',
    ),

    match_arm: $ => prec.right(choice(
      seq(
        field('pattern', choice($._expr, $.spread)),
        $._arm_arrow,
        field('value', $._expr),
      ),
      $.spread,
    )),

    _arm_arrow: $ => seq(optional(seq('if', field('guard', $._expr))), '=>'),

    loop_expr: $ => seq(
      'loop',
      optional($._loop_states),
      field('body', $.block),
    ),

    _loop_states: $ => seq('(', repeat(seq($.loop_state, optional(','))), ')'),

    loop_state: $ => seq(
      field('name', $._name),
      optional($._type_ann),
      '=',
      field('value', $._expr),
    ),

    while_expr: $ => seq(
      'while',
      field('condition', $._expr),
      field('body', alias($._header_block, $.block)),
    ),

    for_expr: $ => prec.right(seq(
      $._comp_for,
      $._in_kw,
      field('iterable', $._expr),
      field('body', alias($._header_block, $.block)),
      optional(seq('else', field('else', $.block))),
    )),

    _in_kw: _ => prec.right(PREC.UNARY + 1, seq('in', optional(choice('mut', 'move')))),

    try_expr: $ => prec.right(1, seq(
      'try',
      field('body', $.block),
      $._catch_block,
    )),

    try_result_expr: $ => prec.right(PREC.PREFIX, seq('try', choice($._no_postfix_open, $._no_postfix_brace, $._no_member_dot, field('operand', $._expr)))),

    catch_arm: $ => seq(
      field('pattern', $._expr),
      $._arm_arrow,
      choice(field('value', $._expr), '?'),
    ),

    provide_expr: $ => seq(
      'provide',
      $._provide_list,
      field('body', $.block),
    ),

    _provide_list: $ => seq(anyBrace($), repeat(seq(optional(choice('mut', 'move')), $._expr, optional(','))), '}'),

    // Contextual concurrency expression heads (compiler/syntax/parse_expr.blood).
    // `scope`, `fork`, `all`, `race`, `race_ok`, and `with_timeout` remain valid identifiers elsewhere via `_ident`.
    scope_expr: $ => prec.dynamic(1, seq(
      'scope',
      optional(seq(
        choice(alias($._no_nl_lparen, '('), '('),
        field('option', $.identifier),
        '=',
        field('max_concurrency', $.number),
        ')',
      )),
      field('body', alias($._header_block, $.block)),
    )),

    fork_expr: $ => prec.dynamic(1, seq(
      'fork',
      field('body', alias($._header_block, $.block)),
    )),

    all_expr: $ => prec.dynamic(1, seq('all', $._arm_block)),

    race_expr: $ => prec.dynamic(1, seq(choice('race', 'race_ok'), $._arm_block)),

    _arm_block: $ => seq(anyBrace($), repeat(seq(field('arm', $._expr), optional(','))), '}'),

    with_timeout_expr: $ => prec.dynamic(1, seq(
      'with_timeout',
      choice(alias($._no_nl_lparen, '('), '('),
      field('duration', $._expr),
      ')',
      field('body', $.block),
    )),

    // `quote` is a keyword only when `{` follows it as a quote expression; otherwise an identifier.
    quote_expr: $ => prec.dynamic(1, seq($.quote_open, alias($._header_block, $.block))),

    quote_open: _ => 'quote',

    dollar_hole: $ => prec.right(choice(
      seq('$', field('name', $._ident), optional($._type_ann)),
      seq('$', '(', $._expr, ')'),
    )),

    assert_expr: $ => prec.dynamic(1, prec.right(PREC.PREFIX, seq('assert', choice($._no_postfix_open, $._no_detached_dot, $._expr)))),
    fail_expr: $ => prec.dynamic(1, prec.right(PREC.PREFIX, seq('fail', choice($._no_postfix_open, $._no_postfix_brace, $._no_detached_dot, $._expr)))),

    // The value is on the same line (`control_value` in `compiler/syntax/parse/control.blood`).
    return_expr: $ => prec.right(PREC.PREFIX, choice(seq('return', optional($._expr)), alias($._return_eol, 'return'))),
    break_expr: $ => prec.right(PREC.PREFIX, choice(seq('break', optional($._expr)), alias($._break_eol, 'break'))),
    continue_expr: $ => prec.right(seq(
      'continue',
      optional($._arg_list),
    )),

    closure: $ => prec.right(PREC.PREFIX, seq(
      $._closure_head,
      field('body', $._expr),
    )),

    _closure_head: $ => seq(
      '|',
      repeat(seq($.closure_parameter, optional(','))),
      '|',
      optional(seq('->', field('return', $._type))),
    ),

    // Trailing pipe closure after an explicit call (`f(a) |x: T| ...`).
    // Mirrors `trailing_closure_follows` (`compiler/syntax/parse/closure.blood`):
    // the first parameter must carry a type annotation so `f(a) | x | y` stays
    // bitwise OR. Like other line-leading `|` forms, newlines before `|` remain
    // lenient, and `if`/`while`/`for`/`match` headers are not restricted to
    // direct prefer-fields `if` conditions.
    _call_closure_expr: $ => seq(
      field('function', choice($.call_expr, $.generic_call_expr)),
      field('body', alias($._trailing_closure, $.closure)),
    ),

    _trailing_closure: $ => prec.right(PREC.PREFIX, seq(
      '|',
      alias($._typed_closure_parameter, $.closure_parameter),
      optional(','),
      repeat(seq($.closure_parameter, optional(','))),
      '|',
      optional(seq('->', field('return', $._type))),
      field('body', $._expr),
    )),

    _typed_closure_parameter: $ => seq(
      optional($._binder),
      field('name', $._name),
      $._type_ann,
    ),

    closure_parameter: $ => seq(
      optional($._binder),
      field('name', $._name),
      optional($._type_ann),
    ),

    _binder: $ => choice('mut', 'move', 'view'),

    self: _ => 'self',

    // =====================================================================
    // Attributes
    // =====================================================================

    attribute: $ => seq(
      '@',
      $._bare_path,
      optional(seq('(', repeat(seq($.attribute_argument, optional(','))), ')')),
    ),

    attribute_argument: $ => choice(
      seq(field('key', $._name), ':', field('value', $._expr)),
      $._expr,
    ),

    pin: _ => token(seq('@#', /[0-9a-fA-F]+/)),

    // =====================================================================
    // Lexical
    // =====================================================================

    // Contextual words accepted as plain identifiers (compiler/syntax/parse_words.blood).
    // Most stay at prec(-1) so the keyword form wins without a GLR fork when followed
    // by its construct; words still used as variables before `{`, `(`, or uncomma'd
    // match arms stay at default precedence with explicit `conflicts:` entries above.
    _view_ident: $ => choice(
      $.identifier,
      prec(-1, alias(choice(...CONTEXT_WORDS), $.identifier)),
      alias(choice($._view_eol, $._assert_name), $.identifier),
      alias(choice(...FORK_CONTEXT_WORDS), $.identifier),
    ),

    _ident: $ => choice(
      $.identifier,
      prec(-1, alias(choice(...CONTEXT_WORDS, ...VIEW_EXCLUDED_WORDS), $.identifier)),
      alias(choice($._view_eol, $._assert_name), $.identifier),
      alias(choice(...FORK_CONTEXT_WORDS), $.identifier),
    ),

    _view_name: $ => choice($._view_ident, $.raw_identifier),
    _name: $ => choice($._ident, $.raw_identifier),

    identifier: _ => /[A-Za-z_][A-Za-z0-9_]*/,

    raw_identifier: _ => /r#[A-Za-z_][A-Za-z0-9_]*/,

    doc_comment: _ => token(prec(1, /\/\/\/[^\n]*/)),

    line_comment: _ => token(/\/\/[^\n]*/),

    boolean: _ => choice('true', 'false'),

    number: _ => token(choice(
      /0[xX][0-9a-fA-F]([0-9a-fA-F_]*[0-9a-fA-F])?(u8|u16|u32|u64|i8|i16|i32|i64)?/,
      /0[oO][0-7]([0-7_]*[0-7])?(u8|u16|u32|u64|i8|i16|i32|i64)?/,
      /0[bB][01]([01_]*[01])?(u8|u16|u32|u64|i8|i16|i32|i64)?/,
      /[0-9]([0-9_]*[0-9])?\.[0-9]([0-9_]*[0-9])?([eE][-+]?[0-9]([0-9_]*[0-9])?)?_?(f32|f64)?/,
      /[0-9]([0-9_]*[0-9])?[eE][-+]?[0-9]([0-9_]*[0-9])?_?(f32|f64)?/,
      /[0-9]([0-9_]*[0-9])?(_?(f32|f64)|u8|u16|u32|u64|i8|i16|i32|i64)?/,
    )),

    string: $ => seq('"', $._string_rest),

    _string_rest: $ => seq(
      repeat(choice(
        $.interpolation_name,
        $.interpolation_expression,
        $.escape_sequence,
        $.string_dollar,
        $.string_dollar_raw,
        $.string_content,
      )),
      '"',
    ),

    // A name directly before a string, as in `sql"SELECT 1"`.
    tagged_string: $ => seq(
      field('tag', $.path),
      field('string', choice(
        alias($._tagged_string, $.string),
        alias($._tagged_block_string, $.block_string),
      )),
    ),

    _tagged_string: $ => seq(alias(token.immediate('"'), '"'), $._string_rest),

    // In the name of a test, `$name` and `${...}` are text (`item_test_name` in
    // `compiler/syntax/parse/item.blood`).
    _test_name: $ => seq(
      '"',
      repeat(choice(
        alias($.interpolation_name, $.string_content),
        alias(token(/\$\{([^"{}]|"[^"{}]*")*\}/), $.string_content),
        alias(token(/\$\{/), $.string_content),
        $.escape_sequence,
        $.string_dollar,
        $.string_dollar_raw,
        $.string_content,
      )),
      '"',
    ),

    // `$$` is a literal dollar; a `$` starting nothing else is raw text.
    string_dollar: _ => token('$$'),

    string_dollar_raw: _ => token(prec(-1, /\$/)),

    interpolation_name: _ => token(seq('$', /[A-Za-z_][A-Za-z0-9_]*/)),

    interpolation_expression: $ => seq(token(/\$\{/), $._expr, '}'),

    escape_sequence: _ => token(/\\([^xu\n]|x[0-9a-fA-F]{2}|u\{\+?[0-9a-fA-F]+\})/),

    block_string: _ => token(BLOCK_STRING),

    _tagged_block_string: _ => token.immediate(BLOCK_STRING),

    bytes_string: _ => token(/b"([^"\\\n]|\\[^\n])*"/),

    c_string: _ => token(/c"([^"\\\n]|\\[^\n])*"/),

    char: _ => token(/'([^'\\\n]|\\[^\n])+'/),
  },
});
