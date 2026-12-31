(table
  [
    (bare_key)
    (dotted_key)
  ] @name @definition.section) @scope.section

(table
  (quoted_key) @name) @scope.section

(table_array_element
  [
    (bare_key)
    (dotted_key)
    (quoted_key)
  ] @name) @scope.section
