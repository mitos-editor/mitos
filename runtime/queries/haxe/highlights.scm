(identifier) @variable

(comment) @comment

; Preprocessor Statement
; --------
(preprocessor_statement) @tag

; (metadata name: (identifier) @type) @tag
; MetaData
; --------
(metadata) @tag

(metadata
  name: (identifier) @type) @tag

; Generic/Type Params
; --------------
(type_params
  "<" @punctuation.bracket
  ">" @punctuation.bracket)

; Declarations
; ------------
(class_declaration
  name: (identifier) @type.definition)

(interface_declaration
  name: (identifier) @type.definition)

(typedef_declaration
  name: (identifier) @type.definition)

(function_declaration
  name: (identifier) @function.definition)

(function_arg
  name: (identifier) @variable.parameter)

; Expressions
; -----------
; (call_expression name: (identifier) @variable.parameter)
; Member access. Before the call rule below so a method call `o.m()` reclaims
; @function, while a plain `o.field` stays a member.
(member_expression
  member: (identifier) @variable.other.member)

(call_expression
  object: (identifier) @function.call)

(call_expression
  object: (member_expression
    member: (identifier) @function.method.call))

; Literals
; --------
; [(keyword) (null)] @keyword
; (type) @type
(type_name) @type

(package_name) @namespace

(type
  (identifier) @type
  !built_in)

(type
  built_in: (identifier) @type.builtin)

(integer) @constant.numeric.integer

(float) @constant.numeric.float

(string) @string

(bool) @constant.builtin.boolean

(operator) @operator

(escape_sequence) @constant.character.escape

(null) @constant.builtin

(access_identifiers
  "null" @keyword)

; Keywords
; --------
[
  "abstract"
  "as"
  "break"
  "case"
  "cast"
  "catch"
  "class"
  "continue"
  "default"
  "do"
  "dynamic"
  "else"
  "enum"
  "extends"
  "extern"
  "final"
  "for"
  "function"
  "if"
  "implements"
  "import"
  "in"
  "inline"
  "interface"
  "macro"
  "operator"
  "overload"
  "override"
  "package"
  "private"
  "public"
  "return"
  "static"
  "switch"
  "this"
  "throw"
  "try"
  "typedef"
  "untyped"
  "using"
  "var"
  "while"
] @keyword

(function_declaration
  name: "new" @constructor.definition)

(call_expression
  "new" @keyword
  constructor: (type_name) @constructor.call)

; Tokens
; ------
":" @punctuation.special

(pair
  [
    ":"
    "=>"
  ] @punctuation.special)

[
  "("
  ")"
  "["
  "]"
  "{"
  "}"
] @punctuation.bracket

;
[
  ;   ";"
  ;   "?."
  ;   "."
  ","
] @punctuation.delimiter

; Interpolation
; -------------
(interpolation
  "$" @punctuation.special)

(interpolation
  "${" @punctuation.special
  "}" @punctuation.special) @embedded

(function_declaration
  name: (identifier) @function.declaration
  !body)
