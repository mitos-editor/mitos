(class_declaration
  name: (identifier) @name @definition.class) @scope.class

(interface_declaration
  name: (identifier) @name @definition.interface) @scope.interface

(record_declaration
  name: (identifier) @name @definition.class) @scope.class

(enum_declaration
  name: (identifier) @name @definition.class) @scope.enum

(method_declaration
  name: (identifier) @name @definition.function) @scope.function

(constructor_declaration
  name: (identifier) @name @definition.function) @scope.function

(compact_constructor_declaration
  name: (identifier) @name @definition.function) @scope.function

(field_declaration
  declarator: (variable_declarator
    name: (identifier) @definition.constant))

(enum_constant
  name: (identifier) @definition.constant)
