[
  (block)
  (impl)
  (attribute)
  (generic_parameters)
  (parameter_list)
  (impl)
  (trait)
  (enum_body)
  (enum_member)
  (mod)
  (reset)
  (initial)
  (match_block)
  (lambda_params)
  (paren_expression)
  (turbofish)
  (stage_reference)
  (argument_list)
  (braced_parameter_list)
  (tuple_literal)
  (array_type)
  (array_literal)
  (array_pattern)
  (index)
  (tuple_pattern)
] @rainbow.scope

[
  "["
  "]"
  "("
  ")"
  "{"
  "}"
  "$("
] @rainbow.bracket

(generic_list
  [
    "<"
    ">"
  ] @rainbow.bracket) @rainbow.scope

(generic_parameters
  [
    "<"
    ">"
  ] @rainbow.bracket) @rainbow.scope

(turbofish
  [
    "::<"
    "::$<"
    ">"
  ] @rainbow.bracket) @rainbow.scope

(named_type_unpack) @rainbow.scope
