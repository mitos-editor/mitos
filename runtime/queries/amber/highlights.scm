(comment) @comment

(doc_comment) @comment.line.documentation

(builtin) @function.builtin

[
  "if"
  "loop"
  "for"
  "return"
  "fun"
  "else"
  "then"
  "break"
  "continue"
  "and"
  "or"
  "not"
  "let"
  "pub"
  "main"
  "test"
  "import"
  "from"
  "as"
  "in"
  "fail"
  "failed"
  "nameof"
  "is"
] @keyword

(command_modifier) @keyword.storage.modifier

[
  ".."
  "..="
  "|"
] @operator

; Literals
(boolean) @constant.builtin.boolean

(integer) @constant.numeric.integer

(number) @constant.numeric.float

(null) @constant.builtin

(string) @string

(status) @keyword

; Highlight only command delimiters, not content (bash injection handles content)
(command
  "$" @string)

(handler) @keyword

(block) @punctuation.delimiter

(variable_init) @keyword

(variable_assignment) @punctuation.delimiter

(variable) @variable

(escape_sequence) @constant.character.escape

(type_name_symbol) @type

(interpolation) @punctuation.delimiter

(reference) @keyword

(preprocessor_directive) @comment

(shebang) @comment

(function_definition
  name: (variable) @function.method.definition)

(function_call
  name: (variable) @function.method.call)

(import_statement
  "pub" @keyword
  "import" @keyword
  "from" @keyword)
