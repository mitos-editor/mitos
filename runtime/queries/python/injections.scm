((comment) @injection.content
  (#set! injection.language "comment"))

; Match subprocess module functions that take shell command string literals
; https://docs.python.org/3/library/subprocess.html
; e.g.
; ```python
; subprocess.run("ls -la", shell=True)
; subprocess.Popen("echo hello")
; ```
(call
  function: (attribute
    object: (identifier) @_module
    (#eq? @_module "subprocess")
    attribute: (identifier) @_function)
  arguments: (argument_list
    .
    (string
      (string_content) @injection.content))
  (#any-of? @_function "run" "Popen" "call" "check_call" "check_output")
  (#set! injection.language "bash"))

; Match imported subprocess functions
; e.g.
; ```python
; from subprocess import run
; run("ls")
; ```
(call
  function: (identifier) @_fn
  arguments: (argument_list
    (string
      (string_content) @injection.content))
  (#any-of? @_fn "run" "Popen" "call" "check_call" "check_output")
  (#set! injection.language "bash"))

; Match os module functions that take shell command string literals
; https://docs.python.org/3/library/os.html
; e.g.
; ```python
; os.system("rm -rf /tmp/test")
; os.popen("echo test")
; ```
(call
  function: (attribute
    object: (identifier) @_module
    (#eq? @_module "os")
    attribute: (identifier) @_function)
  arguments: (argument_list
    .
    (string
      (string_content) @injection.content))
  (#any-of? @_function "system" "popen")
  (#set! injection.language "bash"))

; Match imported os functions
; e.g.
; ```python
; from os import system
; system("ls")
; ```
(call
  function: (identifier) @_fn
  arguments: (argument_list
    (string
      (string_content) @injection.content))
  (#any-of? @_fn "system" "popen")
  (#set! injection.language "bash"))

; Match json.loads function that takes JSON string literals
; https://docs.python.org/3/library/json.html
; e.g.
; ```python
; json.loads('{"key": "value"}')
; ```
(call
  function: (attribute
    object: (identifier) @_module
    (#eq? @_module "json")
    attribute: (identifier) @_function)
  arguments: (argument_list
    .
    (string
      (string_content) @injection.content))
  (#eq? @_function "loads")
  (#set! injection.language "json"))

; Match imported json.loads
; e.g.
; ```python
; from json import loads
; loads('{"key": "value"}')
; ```
(call
  function: (identifier) @_fn
  arguments: (argument_list
    (string
      (string_content) @injection.content))
  (#eq? @_fn "loads")
  (#set! injection.language "json"))

; Match all 9 functions in the `re` module from the standard library that
; that takes a regex pattern as first argument.
; https://docs.python.org/3/library/re.html#functions
(call
  function: (attribute
    object: (identifier) @_module
    (#eq? @_module "re")
    attribute: (identifier) @_function
    (#any-of? @_function
      "compile" "search" "match" "fullmatch" "sub" "subn" "findall" "finditer" "split"))
  arguments: (argument_list
    .
    (string
      (string_content) @injection.content))
  (#set! injection.language "regex"))
