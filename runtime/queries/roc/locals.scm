; SPDX-License-Identifier: MIT
; Adapted from faldor20/tree-sitter-roc at 19cc6243c82b2f706810ea71fb8d89000b68b335.
; Scopes
(file) @local.scope

(expr_body) @local.scope

(anon_fun_expr) @local.scope

; Definitions
(value_declaration
  (decl_left
    (identifier_pattern
      (identifier) @local.definition.variable)))

(value_declaration
  (decl_left
    (_
      (identifier_pattern
        (identifier) @local.definition.variable))))

(value_declaration
  (decl_left
    (_
      (_
        (identifier_pattern
          (identifier) @local.definition.variable)))))

(argument_patterns
  (identifier_pattern
    (identifier) @local.definition.variable.parameter))

(argument_patterns
  (_
    (identifier_pattern
      (identifier) @local.definition.variable.parameter)))

(argument_patterns
  (_
    (_
      (identifier_pattern
        (identifier) @local.definition.variable.parameter))))

(argument_patterns
  (_
    (_
      (_
        (identifier_pattern
          (identifier) @local.definition.variable.parameter)))))

(argument_patterns
  (_
    (_
      (_
        (_
          (identifier_pattern
            (identifier) @local.definition.variable.parameter))))))

(argument_patterns
  (_
    (_
      (_
        (_
          (_
            (identifier_pattern
              (identifier) @local.definition.variable.parameter)))))))

(spread_pattern
  (identifier) @local.definition.variable.parameter)

(match_branch
  pattern: (_
    (identifier_pattern
      (identifier) @local.definition.variable.parameter)))

(tag_pattern
  (_)*
  (identifier_pattern
    (identifier) @local.definition.variable.parameter))

; References
(identifier) @local.reference

; Discards: not local variable references
(field_name) @_

(field_access_expr
  (identifier) @_)

(variable_expr
  (module)
  (identifier) @_)

(tag
  (identifier) @_)

(module) @_

(annotation_pre_colon
  (identifier) @_)

; Keep the call highlight even if the callee resolves to a local binding.
(function_call_pnc_expr
  caller: (variable_expr
    (identifier) @_))

(bin_op_expr
  (operator
    "->")
  .
  (variable_expr
    (identifier) @_))
