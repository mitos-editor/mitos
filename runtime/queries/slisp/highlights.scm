; Keywords
[
  "if"
  "prog"
] @keyword

; Let binding
"let" @keyword

; Apply
(apply_stmt
  .
  (symbol) @function)

((apply_stmt
  .
  (symbol) @function.builtin)
  (#any-of? @function.builtin "+." "-." "*." "/." "flt" "flt?" "trunc"))

; Quasiquote template head (constructed application)
(quasi_list
  .
  (symbol) @function)

; Use module
"use" @keyword

(use_module_global
  (symbol) @namespace)

(use_module_select
  .
  (symbol) @namespace)

(use_item_group
  .
  (symbol) @namespace)

; Only top-level aliases always refer to modules.
(use_module
  (use_alias
    name: (symbol) @namespace
    alias: (symbol) @namespace))

; Val definition
"val" @keyword

(val_definition
  name: (symbol) @constant)

; External definitions
"ext" @keyword

(external_definition
  name: (symbol) @function)

(external_definition
  signature: (signature
    (symbol) @variable.parameter
    (external_type) @type.builtin))

(external_definition
  docstring: (string) @string.documentation)

(external_definition
  return_type: (external_type) @type.builtin)

; Function definitions
"def" @keyword

(function_definition
  name: (symbol) @function.definition)

(function_definition
  parameters: (parameters
    (symbol) @variable.parameter))

(function_definition
  docstring: (string) @string.documentation)

; Macro definitions
"mac" @keyword

(macro_definition
  name: (symbol) @function.definition)

(macro_definition
  parameters: (parameters
    (symbol) @variable.parameter))

(macro_definition
  docstring: (string) @string.documentation)

; Lambda
"\\" @keyword

(lambda_stmt
  parameters: (parameters
    (symbol) @variable.parameter))

(lambda_stmt
  docstring: (string) @string.documentation)

; Decons bindings.
(decons_stmt
  (symbol) @variable.parameter)

(decons_item
  (symbol) @variable.parameter)

; Atoms
(char) @constant.character

(comment) @comment

(number) @constant.numeric

(float) @constant.numeric.float

(string) @string

; Punctuation
[
  "("
  ")"
] @punctuation.bracket

; Operators
(ampersand) @operator

(colon) @operator

(dot) @operator

(tilde) @operator

(tilde_splice) @operator

(backquote) @operator

(quote) @operator

(unquote) @operator

(unquote_splice) @operator

; Highlight wildcard as constant
(wildcard) @constant.builtin

; Highlight nil as constant
"nil" @constant.builtin

; Highlight as t as boolean constant
"T" @constant.builtin.boolean

; Highlight variable names used in anamorphic macros.
"it" @variable.builtin

((symbol) @variable.builtin
  (#eq? @variable.builtin "self"))

; Highlight generated symbols (#name) used for macro hygiene.
(gensym) @variable.special
