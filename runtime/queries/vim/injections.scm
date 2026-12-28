; Only script commands take embedded code. Other commands also have arguments.
(command
  name: (command_name) @injection.language
  [
    (arguments) @injection.content
    (heredoc
      (body) @injection.content)
  ]
  (#any-of? @injection.language "lua" "ruby" "perl" "python" "tcl"))

(command
  name: (command_name) @_name
  [
    (arguments) @injection.content
    (heredoc
      (body) @injection.content)
  ]
  (#any-of? @_name "py" "pyt" "pyth" "pytho" "py3" "python3" "pyx" "pythonx")
  (#set! injection.language "python"))

(command
  name: (command_name) @_name
  [
    (arguments) @injection.content
    (heredoc
      (body) @injection.content)
  ]
  (#eq? @_name "rub")
  (#set! injection.language "ruby"))

(command
  name: (command_name) @_name
  [
    (arguments) @injection.content
    (heredoc
      (body) @injection.content)
  ]
  (#any-of? @_name "pe" "per")
  (#set! injection.language "perl"))

(command
  name: (command_name) @_name
  [
    (arguments) @injection.content
    (heredoc
      (body) @injection.content)
  ]
  (#any-of? @_name "mz" "mzs" "mzsc" "mzsch" "mzsche" "mzschem" "mzscheme")
  (#set! injection.language "scheme"))

([
  (comment)
  (line_continuation_comment)
] @injection.content
  (#set! injection.language "comment"))
