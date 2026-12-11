; Scopes
(file) @local.scope
(expr_body) @local.scope
(anon_fun_expr) @local.scope

; Definitions
(value_declaration
  (decl_left (identifier_pattern (identifier) @local.definition.variable)))
(value_declaration
  (decl_left (_ (identifier_pattern (identifier) @local.definition.variable))))
(value_declaration
  (decl_left (_ (_ (identifier_pattern (identifier) @local.definition.variable)))))
(argument_patterns (identifier_pattern (identifier) @local.definition.variable.parameter))
(argument_patterns (_ (identifier_pattern (identifier) @local.definition.variable.parameter)))
(argument_patterns (_ (_ (identifier_pattern (identifier) @local.definition.variable.parameter))))
(argument_patterns (_ (_ (_ (identifier_pattern (identifier) @local.definition.variable.parameter)))))
(argument_patterns (_ (_ (_ (_ (identifier_pattern (identifier) @local.definition.variable.parameter))))))
(argument_patterns (_ (_ (_ (_ (_ (identifier_pattern (identifier) @local.definition.variable.parameter)))))))
(spread_pattern (identifier) @local.definition.variable.parameter)
(match_branch pattern: (_ (identifier_pattern (identifier) @local.definition.variable.parameter)))
(tag_pattern (_)* (identifier_pattern (identifier) @local.definition.variable.parameter))

; References
(identifier) @local.reference

; Discards: not local variable references
(field_name) @_
(field_access_expr (identifier) @_)
(tag (identifier) @_)
(module) @_
(annotation_pre_colon (identifier) @_)
