; SPDX-License-Identifier: MIT
; Adapted from faldor20/tree-sitter-roc at 19cc6243c82b2f706810ea71fb8d89000b68b335.

; Expressions and blocks
[
  (record_expr)
  (list_expr)
  (tuple_expr)
  (parenthesized_expr)
  (nominal_record_expr)
  (nominal_constructor_expr)
  (function_call_pnc_expr)
  (anon_fun_expr)
  (operator_as_function_expr)
  (body_expression)
  (match_expr)
  (interpolation_char)
  (string_pattern_capture)
] @rainbow.scope

; Types
[
  (record_type)
  (tuple_type)
  (tags_type)
  (parenthesized_type)
  (apply_type)
  (tag_type)
  (function_type)
  (nominal_methods)
] @rainbow.scope

; Patterns
[
  (record_pattern)
  (list_pattern)
  (tuple_pattern)
  (paren_pattern)
  (tag_pattern)
  (disjunct_pattern)
  (nominal_record_pattern)
  (nominal_constructor_pattern)
] @rainbow.scope

; Headers and declarations
[
  (static_dispatch_list)
  (provides_list)
  (packages_list)
  (module_exposes)
  (exposing)
  (platform_exposes)
  (requires)
  (platform_symbol_map)
] @rainbow.scope

[
  "("
  ")"
  "["
  "]"
  "{"
  "}"
  "|"
  ".{"
  ".("
  "${"
] @rainbow.bracket
