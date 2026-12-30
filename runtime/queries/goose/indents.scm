; SPDX-License-Identifier: Apache-2.0
; From aardappel/goose at 96bc6e2d0efaa1dd87ec1b645d9f6a799590c242.
; Modified for Mitos to indent multiline indexing and slicing.
; Delimited bodies and lists; a closing delimiter cancels its indent.
[
  (block)
  (field_declaration_list)
  (enum_declaration)
  (extern_block)
  (match_expression)
  (const_for_arms)
  (initializer_list)
  (function_value)
  (parameters)
  (argument_list)
  (parenthesized_expression)
  (array_literal)
  (index_expression)
  (slice_expression)
  (const_for_constants)
] @indent

[
  "}"
  ")"
  "]"
] @outdent
