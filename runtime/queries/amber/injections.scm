; Inject bash into command content
((command_content) @injection.content
  (#set! injection.language "bash"))

; Inject markdown into documentation comments (///)
((doc_comment) @injection.content
  (#set! injection.language "markdown")
  (#set! injection.combined))

((comment) @injection.content
  (#set! injection.language "comment"))
