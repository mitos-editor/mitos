(identifier) @variable

((identifier) @constant
  (#match? @constant "^[A-Z][A-Z_0-9]*$"))

(scope) @namespace

((scoped_identifier
  (scope) @namespace
  (identifier) @constant.builtin.boolean)
  (#eq? @namespace "v:")
  (#any-of? @constant.builtin.boolean "true" "false"))

((scoped_identifier
  (scope) @namespace
  (identifier) @constant.builtin)
  (#eq? @namespace "v:")
  (#any-of? @constant.builtin "null" "none"))

[
  (option)
  (env_variable)
  (register)
  (option_name)
] @variable.builtin

(field_expression
  field: (identifier) @variable.other.member)

; Functions
(function_declaration
  name: [
    (identifier) @function.definition
    (scoped_identifier
      (identifier) @function.definition)
    (field_expression
      field: (identifier) @function.method.definition)
  ])

(call_expression
  function: [
    (identifier) @function.call
    (scoped_identifier
      (identifier) @function.call)
    (field_expression
      field: (identifier) @function.method.call)
  ])

(method_expression
  function: [
    (identifier) @function.method.call
    (scoped_identifier
      (identifier) @function.method.call)
  ])

(parameters
  (identifier) @variable.parameter)

(default_parameter
  name: (identifier) @variable.parameter)

(lambda_expression
  (identifier) @variable.parameter
  .
  [
    ","
    "->"
  ])

; Control flow
[
  "if"
  "else"
  "elseif"
  "endif"
] @keyword.control.conditional

[
  "try"
  "catch"
  "finally"
  "endtry"
] @keyword.control.exception

[
  "for"
  "endfor"
  "in"
  "while"
  "endwhile"
] @keyword.control.repeat

[
  "function"
  "endfunction"
] @keyword.function

[
  "abort"
  "closure"
  "dict"
  "range"
] @keyword.storage.modifier

; Ex commands and their abbreviations
(command_name) @keyword

(command
  name: (command_name) @keyword.control.return
  (#any-of? @keyword.control.return "retu" "retur" "return" "fini" "finis" "finish"))

(command
  name: (command_name) @keyword.control.exception
  (#any-of? @keyword.control.exception "th" "thr" "thro" "throw"))

(command
  name: (command_name) @keyword.control.repeat
  (#any-of? @keyword.control.repeat "brea" "break"))

(command
  name: (command_name) @keyword.control.repeat
  (#any-of? @keyword.control.repeat "con" "cont" "conti" "contin" "continu" "continue"))

(command_modifier
  name: (command_name) @keyword.storage.modifier)

(command_statement
  defined: (command_name) @function.macro)

(command_statement
  replacement: (arguments) @string)

(user_command
  name: (command_name) @function.macro)

(attribute_name) @variable.parameter

(command
  name: (command_name) @keyword
  arguments: (arguments) @constant
  (#any-of? @keyword "norm" "norma" "normal"))

(command
  name: (command_name) @keyword
  arguments: (arguments) @string
  (#any-of? @keyword
    "colo" "color" "colors" "colorsc" "colorsch" "colorsche" "colorschem" "colorscheme"))

(command
  name: (command_name) @keyword
  arguments: (arguments) @string.special
  (#any-of? @keyword
    "scripte" "scripten" "scriptenc" "scriptenco" "scriptencod" "scriptencodi" "scriptencodin"
    "scriptencoding"))

(command
  name: (command_name) @keyword
  arguments: (arguments) @string.special.path
  (#any-of? @keyword
    "e" "ed" "edi" "edit" "ex" "fin" "find" "vi" "vis" "visu" "visua" "visual" "vie" "view" "so"
    "sou" "sour" "sourc" "source" "ru" "run" "runt" "runti" "runtim" "runtime"))

(command
  name: (command_name) @keyword
  arguments: (arguments) @keyword.storage.modifier
  (#any-of? @keyword "filet" "filety" "filetyp" "filetype"))

(command
  name: (command_name) @keyword
  arguments: (arguments) @type
  (#any-of? @keyword "echoh" "echohl"))

; Mappings and autocommands
(map_argument) @constant.builtin

(keycode) @constant.character.escape

(menu_priority) @constant.numeric

[
  "augroup"
  "END"
] @keyword

(augroup_name) @namespace

(au_event) @constant

(au_pattern) @string.special

(au_option) @keyword.storage.modifier

; Highlight groups and syntax rules
(hl_group) @type

(hl_key) @variable.parameter

(hl_value) @constant

"NONE" @constant.builtin

[
  "default"
  "link"
  "clear"
  "enable"
  "manual"
  "on"
  "off"
  "reset"
  "case"
  "spell"
  "foldlevel"
  "iskeyword"
  "keyword"
  "match"
  "cluster"
  "region"
  "include"
  "sync"
  "list"
  "conceal"
  "fromstart"
  "ccomment"
  "linecont"
  "grouphere"
  "groupthere"
] @keyword

(syntax_argument
  name: _ @keyword)

(syntax_region_pattern
  name: _ @keyword)

(keyword) @string

(value) @constant

(pattern_offset) @string.special

(filename) @string.special.path

; Options with expression values are parsed directly by the grammar.
(set_value) @string

((set_value) @constant.numeric
  (#match? @constant.numeric "^[0-9]+([.][0-9]+)?$"))

(set_item
  option: (option_name) @variable.builtin
  value: [
    (identifier) @function.reference
    (scoped_identifier
      (identifier) @function.reference)
    (field_expression
      field: (identifier) @function.reference)
  ]
  (#any-of? @variable.builtin
    "tagfunc" "tfu" "completefunc" "cfu" "omnifunc" "ofu" "operatorfunc" "opfunc" "findfunc" "ffu"
    "thesaurusfunc" "tsrfu" "quickfixtextfunc" "qftf"))

; Literals
[
  (string_literal)
  (interpolated_string)
  (replacement)
] @string

(integer_literal) @constant.numeric.integer

(float_literal) @constant.numeric.float

(blob_literal) @constant.numeric

(pattern) @string.regexp

(flags) @constant.character.escape

(literal_key) @variable.other.member

(heredoc
  (body) @string)

(heredoc
  (parameter) @keyword)

[
  (marker_definition)
  (endmarker)
] @label

; Operators
[
  "||"
  "&&"
  "??"
  "&"
  "&vi"
  "&vim"
  "+"
  "-"
  "*"
  "/"
  "%"
  "."
  ".."
  "!"
  "is"
  "is#"
  "is?"
  "isnot"
  "isnot#"
  "isnot?"
  "=="
  "==#"
  "==?"
  "!="
  "!=#"
  "!=?"
  ">"
  ">#"
  ">?"
  ">="
  ">=#"
  ">=?"
  "<"
  "<#"
  "<?"
  "<="
  "<=#"
  "<=?"
  "=~"
  "=~#"
  "=~?"
  "!~"
  "!~#"
  "!~?"
  "="
  "+="
  "-="
  "*="
  "/="
  "%="
  ".="
  "..="
  "^="
] @operator

(set_item
  [
    "?"
    ":"
  ] @operator)

(ternary_expression
  [
    "?"
    ":"
  ] @keyword.operator)

; Punctuation
[
  "("
  ")"
  "{"
  "}"
  "["
  "]"
  "#{"
] @punctuation.bracket

[
  (bang)
  (spread)
  "%!"
] @punctuation.special

(interpolation
  [
    "{"
    "%{"
    "}"
    "%}"
  ] @punctuation.special)

(field_expression
  "." @punctuation.delimiter)

[
  ","
  ";"
  "|"
  "->"
] @punctuation.delimiter

(dictionary_entry
  ":" @punctuation.delimiter)

(slice_expression
  ":" @punctuation.delimiter)

(shebang) @keyword.directive

[
  (comment)
  (line_continuation_comment)
] @comment
