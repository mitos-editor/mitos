[
  (method
    name: (_) @name)
  (singleton_method
    name: (_) @name)
] @scope.function

(alias
  name: (_) @name) @scope.function

(setter
  (identifier) @_ignore)

; Class definitions
((comment)* @doc
  .
  [
    (class
      name: [
        (constant) @name
        (scope_resolution
          name: (_) @name)
      ]) @definition.class
    (singleton_class
      value: [
        (constant) @name
        (scope_resolution
          name: (_) @name)
      ]) @definition.class
  ]
  (#strip! @doc "^#\\s*")
  (#select-adjacent! @doc @definition.class))

; Module definitions
(module
  name: [
    (constant) @name
    (scope_resolution
      name: (_) @name)
  ]) @definition.module

; Calls
(call
  method: (identifier) @name) @reference.call

([
  (identifier)
  (constant)
] @name @reference.call
  (#is-not? local)
  (#not-match? @name "^(lambda|load|require|require_relative|__FILE__|__LINE__)$"))
