(message
  (message_name
    (identifier) @name @definition.class)) @scope.class

(enum
  (enum_name
    (identifier) @name @definition.class)) @scope.enum

(service
  (service_name
    (identifier) @name @definition.class)) @scope.class

(rpc
  (rpc_name
    (identifier) @name @definition.function)) @scope.function

(enum_variant_name
  (identifier) @definition.constant)

(field_name
  (identifier) @definition.constant)
