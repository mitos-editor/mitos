(anon_fun_expr (expr_body) @function.inside) @function.around
(value_declaration (expr_body) @function.inside) @function.around

(argument_patterns (_) @parameter.inside)
(function_type (_) @parameter.inside)
(function_call_pnc_expr
  (parenthesized_expr (expr_body) @parameter.inside))
(function_call_pnc_expr
  args: (_) @parameter.around)

[
  (annotation_type_def)
  (alias_type_def)
  (opaque_type_def)
  (nominal_type_def)
] @class.inside @class.around

(expect (expr_body) @test.inside) @test.around

(line_comment) @comment.around
(doc_comment) @comment.around
