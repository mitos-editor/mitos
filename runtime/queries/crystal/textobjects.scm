; Leading comments can be siblings of the expressions body.
[
  (class_def
    [
      (comment)
      (expressions)
    ]* @class.inside)
  (struct_def
    [
      (comment)
      (expressions)
    ]* @class.inside)
  (module_def
    [
      (comment)
      (expressions)
    ]* @class.inside)
  (lib_def
    [
      (comment)
      (expressions)
    ]* @class.inside)
  (enum_def
    [
      (comment)
      (expressions)
    ]* @class.inside)
] @class.around

(param_list
  ([
    (param)
    (splat_param)
    (double_splat_param)
    (block_param)
    (fun_param)
  ] @parameter.inside
    .
    ","? @parameter.around) @parameter.around)

(method_def
  body: (_)? @function.inside) @function.around

(block
  body: (_)? @function.inside) @function.around

(comment) @comment.inside

(comment)+ @comment.around

(array
  (_) @entry.around)
