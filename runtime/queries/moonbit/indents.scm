[
  (block_expression)
  (loop_expression)
  (match_expression)
  (struct_expression)
  (struct_definition)
  (enum_definition)
  (enumview_definition)
  (attribute_array)
  (trait_definition)
  (impl_definition)
  (apply_expression)
  (dot_apply_expression)
  (arguments)
  (parameters)
] @indent

[
  ")"
  "}"
  "]"
] @outdent

; The constructors and the view body share one indentation level.
(enumview_definition
  (block_expression) @outdent)
