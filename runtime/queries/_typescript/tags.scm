(class_declaration
  name: (type_identifier) @name) @scope.class

(class
  name: (type_identifier) @name) @scope.class

(type_alias_declaration
  name: (type_identifier) @name) @scope.type

(enum_declaration
  name: (identifier) @name) @scope.enum

[
  (function_declaration
    name: (identifier) @name)
  (generator_function_declaration
    name: (identifier) @name)
  (function_expression
    name: (identifier) @name)
  (generator_function
    name: (identifier) @name)
] @scope.function

[
  (variable_declarator
    name: (identifier) @name
    value: [
      (arrow_function)
      (function_expression
        !name)
    ])
  (public_field_definition
    name: [
      (property_identifier)
      (private_property_identifier)
    ] @name
    value: [
      (arrow_function)
      (function_expression
        !name)
    ])
  (pair
    key: (property_identifier) @name
    value: [
      (arrow_function)
      (function_expression
        !name)
    ])
] @scope.function

(function_signature
  name: (identifier) @name) @definition.function

(method_signature
  name: (property_identifier) @name) @scope.function

(abstract_method_signature
  name: (property_identifier) @name) @scope.function

(abstract_class_declaration
  name: (type_identifier) @name) @definition.class

(module
  name: (identifier) @name) @definition.module

(interface_declaration
  name: (type_identifier) @name) @definition.interface

(type_annotation
  (type_identifier) @name) @reference.type

(new_expression
  constructor: (identifier) @name) @reference.class
