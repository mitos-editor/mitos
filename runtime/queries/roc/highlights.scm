; SPDX-License-Identifier: MIT
; Adapted from faldor20/tree-sitter-roc at 19cc6243c82b2f706810ea71fb8d89000b68b335.
; Comments
(line_comment) @comment.line

(doc_comment) @comment.block.documentation

; Variables
(identifier) @variable

; Bindings introduced by patterns
(argument_patterns
  (identifier_pattern
    (identifier) @variable.parameter))

(argument_patterns
  (_
    (identifier_pattern
      (identifier) @variable.parameter)))

(argument_patterns
  (_
    (_
      (identifier_pattern
        (identifier) @variable.parameter))))

(argument_patterns
  (_
    (_
      (_
        (identifier_pattern
          (identifier) @variable.parameter)))))

(argument_patterns
  (_
    (_
      (_
        (_
          (identifier_pattern
            (identifier) @variable.parameter))))))

(argument_patterns
  (_
    (_
      (_
        (_
          (_
            (identifier_pattern
              (identifier) @variable.parameter)))))))

(spread_pattern
  (identifier) @variable.parameter)

(match_branch
  pattern: (_
    (identifier_pattern
      (identifier) @variable.parameter)))

(tag_pattern
  (_)*
  (identifier_pattern
    (identifier) @variable.parameter))

(identifier_pattern
  (identifier) @variable.parameter)

(value_declaration
  (decl_left
    (identifier_pattern
      (identifier) @variable)))

(wildcard_pattern) @variable.builtin

; Record fields and member access
(field_name) @variable.other.member

(field_access_expr
  (identifier) @variable.other.member)

(variable_expr
  (module)
  (identifier) @variable.other.member)

(record_field_pattern
  (_
    (identifier) @variable))

; Modules
(module) @namespace

; Types
(concrete_type) @type

(tag_type) @type.enum.variant

(bound_variable) @type.parameter

(inferred) @comment.unused

((concrete_type) @type.builtin
  (#any-of? @type.builtin
    "Bool" "Box" "Dec" "Decode" "Dict" "Encode" "F32" "F64" "Hash" "Inspect" "Int" "I8" "I16" "I32"
    "I64" "I128" "List" "Num" "Result" "Set" "Str" "U8" "U16" "U32" "U64" "U128"))

(alias_type_def
  (apply_type
    (concrete_type) @type.definition))

(opaque_type_def
  (apply_type
    (concrete_type) @type.definition))

(nominal_type_def
  (apply_type
    (concrete_type) @type.definition))

; Strings
(string) @string

(multiline_string) @string

(const_pattern
  (string_pattern_capture)) @string

(package_uri) @string.special.url

(escape_char) @constant.character.escape

(char) @constant.character

(interpolation_char
  "${" @punctuation.special)

(interpolation_char
  "}" @punctuation.special)

(string_pattern_capture
  "${" @punctuation.special)

(string_pattern_capture
  "}" @punctuation.special)

; Numbers
(float) @constant.numeric.float

((number_with_suffix) @constant.numeric.float
  (#match? @constant.numeric.float "^[+-]?[0-9][0-9_]*(\\.[0-9]|[eE])"))

(int) @constant.numeric.integer

(xint) @constant.numeric.integer

((number_with_suffix) @constant.numeric.integer
  (#not-match? @constant.numeric.integer "^[+-]?[0-9][0-9_]*(\\.[0-9]|[eE])"))

; Keywords
[
  "for"
  "while"
] @keyword.control.repeat

"import" @keyword.control.import

[
  "if"
  "else"
  (match)
] @keyword.control.conditional

"return" @keyword.control.return

[
  "app"
  (as)
  "as"
  (break_expr)
  "crash"
  "expect"
  "exposing"
  "hosted"
  "in"
  "module"
  "package"
  "packages"
  "platform"
  "provides"
  "requires"
  "targets"
  (to)
  "var"
  (where)
] @keyword.control

"dbg" @function.builtin

; Functions
(annotation_type_def
  (annotation_pre_colon
    (identifier) @variable))

(annotation_type_def
  (annotation_pre_colon
    (identifier) @function.declaration)
  (function_type))

(annotation_type_def
  (annotation_pre_colon
    (identifier) @function.declaration)
  (where_implements
    type: (function_type)))

(value_declaration
  (decl_left
    (identifier_pattern
      (identifier) @function))
  (expr_body
    (anon_fun_expr)))

(value_declaration
  (decl_left
    (identifier_pattern
      (identifier) @function))
  (expr_body
    (function_call_pnc_expr
      caller: (anon_fun_expr))))

(value_declaration
  (decl_left
    (identifier_pattern
      (identifier) @function))
  (expr_body
    (bin_op_expr
      part: (function_call_pnc_expr
        caller: (anon_fun_expr)))))

(function_call_pnc_expr
  caller: (variable_expr
    (identifier) @function.call))

(function_call_pnc_expr
  caller: (field_access_expr
    (identifier) @function.method.call))

(function_call_pnc_expr
  caller: (variable_expr
    (module)
    (identifier) @function.method.call))

(bin_op_expr
  (operator
    "->")
  .
  (variable_expr
    (identifier) @function.call))

((inferred_associated_annotation
  (annotation_pre_colon
    (identifier) @function))
  (#match? @function "^(is_eq|to_hash|parser_for|encoder_for|map|map!)$"))

(static_dispatch_target
  (identifier) @function.method)

; Tags (constructors)
(tag
  (identifier) @constructor)

(tag_expr
  (tag
    (identifier) @constructor))

(nominal_constructor_expr
  (tag
    (identifier) @constructor.call))

(function_call_pnc_expr
  caller: (tag_expr
    (tag
      (identifier) @constructor.call)))

(tag_expr
  (tag
    (module) @namespace
    "."
    (identifier) @constant.builtin.boolean)
  (#eq? @namespace "Bool")
  (#any-of? @constant.builtin.boolean "True" "False"))

; Header specials
(import_expr
  (exposing
    (ident
      (identifier) @special)))

(module_header
  (module_exposes
    (ident
      (identifier) @special)))

(module_header
  (module_exposes
    (ident
      (module) @special)))

(app_header
  (packages_list
    (platform_ref) @special))

(app_header
  (provides_list
    (identifier) @special))

; Imports
(import_expr
  (import_path
    (identifier) @namespace))

(import_expr
  (import_ident
    [
      (identifier)
      (module)
    ] @namespace))

; Punctuation
[
  ","
  ":"
  (arrow)
] @punctuation.delimiter

[
  "("
  ")"
  "{"
  "}"
  "["
  "]"
  "|"
  ".{"
  ".("
] @punctuation.bracket

(nominal_methods
  ".{" @punctuation.bracket)

(nominal_methods
  "}" @punctuation.bracket)

; Operators
[
  "="
  "."
  "&"
  "->"
  ".."
  "!"
  "*"
  "-"
  "^"
  (fat_arrow)
  (operator)
  (operator_identifier)
  (suffix_operator)
] @operator

(default_value) @operator
