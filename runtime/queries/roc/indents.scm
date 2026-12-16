; Roc is a layout-sensitive language: the parser already groups indented
; regions into nodes, so indenting the block-like nodes gives correct levels.
[
  (value_declaration)
  (anon_fun_expr)
  (if_expr)
  (match_expr)
  (match_branch)
  (for_expr)
  (while_expr)
  (expect)
  (body_expression)
  (record_expr)
  (list_expr)
  (tuple_expr)
  (parenthesized_expr)
  (nominal_record_expr)
  (nominal_methods)
  (packages)
  (function_call_pnc_expr)
] @indent

; Types own their brackets too: `Kind : [ ... ]`, `{ ... }`, `( ... )`
[
  (tags_type)
  (record_type)
  (tuple_type)
  (parenthesized_type)
  (apply_type)
  (tag_type)
] @indent

; Patterns
[
  (record_pattern)
  (paren_pattern)
  (tag_pattern)
  (disjunct_pattern)
  (nominal_record_pattern)
  (nominal_constructor_pattern)
  (nominal_constructor_expr)
] @indent

; Headers: `app [..] { .. }`, `module [..] exposing [..]`, platform `requires { .. }`
[
  (provides_list)
  (packages_list)
  (module_exposes)
  (exposing)
  (platform_exposes)
  (requires)
  (platform_symbol_map)
  (static_dispatch_list)
] @indent

; An `else if` nests an if_expr inside the else node on the same line; the
; combined capture cancels its own level so the branch body indents once.
(else
  (if_expr) @indent @outdent)

; A `{ .. }` block under `then`/`else` is already covered by the enclosing
; if_expr's level (the `} else {` line sits inside the if, not past it), so the
; combined capture cancels the block's own level. A bare block expression is
; still indented by the plain `(body_expression) @indent` rule above.
(then
  (body_expression) @indent @outdent)

(else
  (body_expression) @indent @outdent)

(anon_fun_expr
  args: (argument_patterns)
  "|" @outdent)

[
  "}"
  ")"
  "]"
  "else"
] @outdent
