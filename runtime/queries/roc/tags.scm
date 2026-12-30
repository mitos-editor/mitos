; SPDX-License-Identifier: MIT
; Adapted from faldor20/tree-sitter-roc at 19cc6243c82b2f706810ea71fb8d89000b68b335.
; A body starting with a lambda's opening pipe gets the function tag below.
((value_declaration
  (decl_left
    (identifier_pattern
      (identifier) @name))
  body: (expr_body) @_body) @definition.constant
  (#not-match? @_body "^\\|"))

(value_declaration
  (decl_left
    (identifier_pattern
      (identifier) @name))
  body: (expr_body
    (anon_fun_expr))) @definition.function

; Type definitions
(alias_type_def
  (apply_type
    (concrete_type) @name)) @definition.type

(opaque_type_def
  (apply_type
    (concrete_type) @name)) @definition.type

(nominal_type_def
  (apply_type
    (concrete_type) @name)) @definition.type

; Platform declaration
(platform_header
  (name) @name) @definition.module

; Call sites
(function_call_pnc_expr
  caller: (variable_expr
    (identifier) @name)) @reference.call

(function_call_pnc_expr
  caller: (field_access_expr
    (identifier) @name)) @reference.call
