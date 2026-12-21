((comment) @injection.content
  (#set! injection.language "comment"))

((block_comment) @injection.content
  (#set! injection.language "comment"))

(multiline_string_literal
  (multiline_language_directive
    language: (multiline_language) @injection.language)
  .
  (multiline_language_content) @injection.content)
