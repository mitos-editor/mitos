; should be a heading
(heading
  (text) @name) @definition.section

; should be a label/reference/tag
(heading
  (label) @name) @definition.constant

(content
  (label) @name) @definition.constant
