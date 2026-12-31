; Only the text under the cursor is active when a title has several parts.
; Keep the full heading range for the symbol picker.
(heading
  (text) @name @scope.section) @definition.section

; Use one label for the whole body, including markup for a multipart title.
(section
  [
    (heading
      .
      (_) @name .)
    (heading
      .
      (_)
      .
      (_)) @name
  ]
  (content) @scope.section)

; should be a label/reference/tag
(heading
  (label) @name) @definition.constant

(content
  (label) @name) @definition.constant
