/**
 * Rattle, extending Frigg's version of tree-sitter-rust 0.24.2 (MIT).
 * See UPSTREAM for the language reference and regeneration command.
 */
const rust = require('../rust/grammar');

// Insert clauses between the signature (including `where`) and the body or `;`.
function withContracts($, signature) {
  return seq(...signature.members.slice(0, -1),
    repeat(choice($.contract_clause, $.assembly_clause)), signature.members.at(-1));
}

module.exports = grammar(rust, {
  name: 'rattle',
  externals: ($, rust) => [...rust, $.proof_text],

  rules: {
    function_item: withContracts,
    function_signature_item: withContracts,
    function_modifiers: ($, rust) => repeat1(choice(rust.content, 'final', 'asm')),
    _reserved_identifier: ($, rust) => choice(rust, alias(choice('asm', 'final'), $.identifier)),
    macro_invocation: ($, rust) => choice(rust,
      seq(field('macro', alias('pin', $.identifier)), '!', alias($.delim_token_tree, $.token_tree))),
    associated_type: ($, rust) => seq(optional($.visibility_modifier), rust),

    contract_clause: $ => seq(
      choice(
        seq(choice('requires', 'ensures'), optional('*'), optional(field('name', $.identifier))),
        seq(choice('spec', 'canceled'), optional(field('name', $.identifier))),
        seq('ghost', field('name', $.identifier), ':'),
        seq('always', 'io'), 'total_if', 'panics_only_if',
      ),
      field('body', $.proof_block),
    ),
    assembly_clause: $ => seq('for', field('target', $.string_literal), field('body', $.proof_block)),
    proof_block: $ => seq('{', optional($.proof_text), '}'),
    _declaration_statement: ($, rust) => choice(rust, $.ghost_import, $.ghost_item, $.prove_statement),
    ghost_import: $ => seq('ghost', field('body', $.proof_block), ';'),
    ghost_item: $ => seq('ghost', field('name', $.identifier),
      choice(seq(':', field('type', $.proof_block), optional(seq('=', field('body', $.proof_block)))),
        seq('=', field('body', $.proof_block))), ';'),
    prove_statement: $ => seq('prove!', field('body', $.proof_block), ';'),
    macro_rule: ($, rust) => seq(optional(seq('derive', $.token_tree)), rust),
    _tokens: ($, rust) => choice(rust, $.contract_clause, $.prove_statement,
      prec(-1, alias(choice('always', 'total_if'), $.identifier)),
      seq('ghost', $.identifier, '=', $.proof_block)),
    _expression_ending_with_block: ($, rust) => choice(rust, $.do_expression),
    do_expression: $ => seq('do', field('body', $.block), 'finally', field('alternative', $.block)),
    range_expression: ($, rust) => choice(rust, prec.left(1, seq('..=', $._expression))),

    field_declaration_list: $ => {
      const field = seq(repeat($.attribute_item), choice($.field_declaration, $.ghost_field));
      return seq('{', optional(seq(field, repeat(seq(',', field)), optional(','))), '}');
    },
    ghost_field: $ => seq(optional($.visibility_modifier), 'ghost', field('name', $.identifier), ':', field('body', $.proof_block)),
    field_declaration: ($, rust) => seq(rust.members[0], optional('pin'), ...rust.members.slice(1)),
    ordered_field_declaration_list: $ => {
      const item = seq(repeat($.attribute_item), optional($.visibility_modifier), optional('pin'), field('type', $._type));
      return seq('(', optional(seq(item, repeat(seq(',', item)), optional(','))), ')');
    },
    parameter: ($, rust) => seq(optional('pin'), rust),
    self_parameter: ($, rust) => choice(rust, seq(optional(seq('&', optional($.lifetime))),
      'pin', optional(choice($.mutable_specifier, 'const')), $.self)),
    ref_pattern: ($, rust) => choice(rust, seq('ref', 'pin', choice('const', $.mutable_specifier), $._pattern)),
    let_declaration: ($, rust) => seq('let', optional('pin'), ...rust.members.slice(1)),
    reference_type: ($, rust) => choice(rust, seq('&', optional($.lifetime), 'pin',
      choice('const', $.mutable_specifier), field('type', $._type))),
    reference_expression: ($, rust) => choice(rust, prec(12, seq('&', 'pin',
      choice('const', $.mutable_specifier), field('value', $._expression)))),

    closure_expression: $ => prec(-1, seq(
      optional('static'), optional('async'), optional('move'),
      field('parameters', $.closure_parameters),
      choice(
        seq(optional(seq('->', field('return_type', $._type))), repeat($.contract_clause), field('body', $.block)),
        field('body', choice($._expression, '_')),
      ),
    )),
    async_block: $ => seq('async', optional('move'), repeat($.contract_clause), $.block),

    impl_item: ($, rust) => seq(...rust.members.slice(0, -2),
      optional(seq('as', field('alias', $._type_identifier))), ...rust.members.slice(-2)),
    type_parameter: ($, rust) => choice(rust, seq('level', field('name', $._type_identifier))),
    where_clause: ($, rust) => prec.right(choice(seq(rust, optional($.logic_clause)), $.logic_clause)),
    logic_clause: $ => seq('logic', $._level, optional(',')),
    where_predicate: ($, rust) => choice(rust, seq($.identifier, '>=', $._level),
      seq(field('left', choice($.unit_type, $.function_type)), field('bounds', $.trait_bounds))),
    _level: $ => choice($.integer_literal, seq($.identifier, optional(seq('+', $.integer_literal))), $.proof_block),
    function_type: $ => seq(
      optional($.for_lifetimes),
      prec(15, seq(
        choice(field('trait', choice($._type_identifier, $.scoped_type_identifier)),
          seq(optional($.function_modifiers), 'fn')),
        optional($.type_arguments), field('parameters', $.parameters),
      )),
      optional(seq('->', field('return_type', $._type))),
    ),
  },
});
