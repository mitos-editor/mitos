; Keep the declarator tag for both prototypes and definitions. The body
; extends the breadcrumb without repeating it on the function name.
(function_definition
  declarator: [
    (function_declarator
      declarator: (identifier) @name)
    (pointer_declarator
      declarator: (function_declarator
        declarator: (identifier) @name))
  ]
  body: (compound_statement) @scope.function)

(function_declarator
  declarator: [
    (identifier)
    (field_identifier)
  ] @definition.function)

(preproc_function_def
  name: (identifier) @definition.function)

(preproc_def
  name: (identifier) @definition.constant)

(type_definition
  declarator: (type_identifier) @definition.type)

(struct_specifier
  name: (type_identifier) @name @definition.struct) @scope.struct

(enum_specifier
  name: (type_identifier) @name @definition.enum) @scope.enum

(union_specifier
  name: (type_identifier) @name @definition.struct) @scope.struct
