(name) @variable

(type) @type

(type
  "const" @type)

[
  "else"
  "if"
  "match"
  "switch"
] @keyword.control.conditional

[
  "export"
  "use"
] @keyword.control.import

[
  "continue"
  "for"
  "break"
] @keyword.control.repeat

"return" @keyword.control.return

[
  "abort"
  "assert"
] @keyword.control.exception

"fn" @keyword.function

[
  "alloc"
  "append"
  "as"
  "bool"
  "case"
  "const"
  "def"
  "defer"
  "delete"
  "enum"
  "free"
  "is"
  "len"
  "let"
  "match"
  "nullable"
  "offset"
  "struct"
  "type"
  "union"
  "yield"
] @keyword

"static" @keyword.storage.modifier

[
  "."
  "!"
  "~"
  "?"
  "*"
  "/"
  "%"
  "+"
  "-"
  "<<"
  ">>"
  "::"
  "<"
  "<="
  ">"
  ">="
  "=="
  "!="
  "&"
  "|"
  "^"
  "&&"
  "||"
  "="
  "+="
  "-="
  "*="
  "/="
  "%="
  "&="
  "|="
  "<<="
  ">>="
  "^="
  "=>"
] @operator

[
  "("
  ")"
  "["
  "]"
  ")"
  "{"
  "}"
] @punctuation.bracket

[
  ":"
  ";"
] @punctuation.delimiter

"..." @special

(comment) @comment

[
  "false"
  "true"
] @constant.builtin.boolean

"null" @constant.builtin

(literal
  "void") @constant.builtin

(string_literal) @string

(escape_sequence) @constant.character.escape

(rune_literal) @string

(integer_literal) @constant.numeric.integer

(floating_literal) @constant.numeric.float

(call_expression
  (postfix_expression
    (nested_expression
      (identifier
        (name) @function.call))))

(call_expression
  (postfix_expression
    (field_access_expression
      selector: (name) @function.method.call)))

(size_expression
  "size" @function.builtin)

(function_declaration
  name: (identifier
    (name) @function.definition))

(parameter
  (name) @variable.parameter)

(field_access_expression
  selector: (name) @variable.other.member)

(decl_attr) @special

(fndec_attrs) @special

(struct_union_field
  (name) @variable.other.member)

(alias_type
  (identifier
    (name) @type))

(unwrapped_alias
  (identifier
    (name) @type))

(function_declaration
  name: (identifier
    (name) @function.declaration)
  !body)
