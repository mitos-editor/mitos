(identifier) @variable

; Upstream: https://github.com/tenzir/tree-sitter-tql/blob/main/queries/tql/highlights.scm
"move" @keyword

"let" @keyword.storage

[
  "and"
  "or"
  "not"
  "in"
] @keyword.operator

[
  "if"
  "else"
  "match"
] @keyword.control.conditional

"this" @variable.builtin

[
  "."
  ":"
] @punctuation.delimiter

[
  "?"
  "..."
  "+"
  "-"
  "*"
  "/"
  "="
  "=>"
  "|"
  "::"
  "=="
  "!="
  ">"
  ">="
  "<"
  "<="
] @operator

[
  "("
  ")"
  "["
  "]"
] @punctuation.bracket

[
  (then_block
    [
      "{"
      "}"
    ] @punctuation.bracket)
  (else_block
    [
      "{"
      "}"
    ] @punctuation.bracket)
  (pipeline_block
    [
      "{"
      "}"
    ] @punctuation.bracket)
  (pipeline_expression
    [
      "{"
      "}"
    ] @punctuation.bracket)
  (match_statement
    [
      "{"
      "}"
    ] @punctuation.bracket)
  (match_arm
    [
      "{"
      "}"
    ] @punctuation.bracket)
  (record
    [
      "{"
      "}"
    ] @punctuation.bracket)
]

(format_replacement
  [
    "{"
    "}"
  ] @punctuation.special)

"," @punctuation.delimiter

"_" @variable.builtin

"null" @constant.builtin

[
  "true"
  "false"
] @constant.builtin.boolean

(dollar_var) @variable

(meta_selector) @attribute

(number) @constant.numeric

(string) @string

(format_expr) @string

(ip) @constant

(subnet) @constant

(time) @constant.numeric

(duration) @constant.numeric

(frontmatter_open) @comment

(frontmatter_close) @comment

(comment) @comment

(invocation
  operator: (entity
    (identifier) @function.call .))

(call_expression
  (entity
    (identifier) @function.call .))

(call_expression
  method: (entity
    (identifier) @function.method.call .))

(qualified_dollar_var
  module: (identifier) @namespace)
