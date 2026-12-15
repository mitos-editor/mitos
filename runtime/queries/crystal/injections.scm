((comment) @injection.content
  (#set! injection.language "comment"))

; Match all literal fragments of the same heredoc, excluding Crystal expressions
; and escapes from the injected content.
((heredoc_body
  .
  [
    (literal_content) @injection.content
    (interpolation)
    (escape_sequence)
  ]+
  .
  (heredoc_end) @_end .)
  (#eq? @_end "SQL")
  (#set! injection.language "sql"))

((heredoc_body
  .
  [
    (literal_content) @injection.content
    (interpolation)
    (escape_sequence)
  ]+
  .
  (heredoc_end) @_end .)
  (#eq? @_end "HTML")
  (#set! injection.language "html"))
