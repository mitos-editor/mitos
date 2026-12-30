; Scopes
(fn_define) @local.scope

; Definitions
(function_header
  (argument_list
    (argument
      (value
        (var
          (local_var) @local.definition.variable.parameter)))))

; References
(local_var) @local.reference
