(pair
  key: [
    (string
      .
      (string_content) @name .)
    (string
      (escape_sequence)) @name
  ]
  value: [
    (object)
    (array)
  ]) @scope.field
