; Value definitions
(value_declaration
  (decl_left (identifier_pattern (identifier) @name))) @definition.constant
(value_declaration
  (decl_left (identifier_pattern (identifier) @name))
  (expr_body (anon_fun_expr))) @definition.function

; Type annotations describe a value
(annotation_type_def
  (annotation_pre_colon (identifier) @name)) @definition.function

; Type definitions
(alias_type_def (apply_type (concrete_type) @name)) @definition.type
(opaque_type_def (apply_type (concrete_type) @name)) @definition.type
(nominal_type_def (apply_type (concrete_type) @name)) @definition.type

; Module-ish headers
(module_header (module_exposes (ident [(identifier) (module)] @name))) @definition.module
(platform_header (name) @name) @definition.module

; Call sites
(function_call_pnc_expr
  caller: (variable_expr (identifier) @name)) @reference.call
(function_call_pnc_expr
  caller: (field_access_expr (identifier) @name)) @reference.call
