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
    .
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
    .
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
    .
    (string
      (string_content) @injection.content))
  (#eq? @_fn "loads")
  (#set! injection.language "json"))

; Match xml.etree.ElementTree functions that take XML string literals
; https://docs.python.org/3/library/xml.etree.elementtree.html
; e.g.
; ```python
; xml.etree.ElementTree.fromstring("<root/>")
; ```
(call
  function: (attribute
    object: (attribute) @_module
    (#eq? @_module "xml.etree.ElementTree")
    attribute: (identifier) @_function)
  arguments: (argument_list
    .
    (string
      (string_content) @injection.content))
  (#any-of? @_function "fromstring" "XML")
  (#set! injection.language "xml"))

; Match imported ElementTree functions
; e.g.
; ```python
; from xml.etree.ElementTree import fromstring, XML
; fromstring("<element>data</element>")
; XML("<selfclosing/>")
; ```
(call
  function: (identifier) @_fn
  arguments: (argument_list
    .
    (string
      (string_content) @injection.content))
  (#any-of? @_fn "fromstring" "XML")
  (#set! injection.language "xml"))

; Also match ET alias pattern
; e.g.
; ```python
; import xml.etree.ElementTree as ET
; ET.fromstring("<root/>")
; ```
(call
  function: (attribute
    object: (identifier) @_alias
    (#any-of? @_alias "ET" "ElementTree")
    attribute: (identifier) @_function)
  arguments: (argument_list
    .
    (string
      (string_content) @injection.content))
  (#any-of? @_function "fromstring" "XML")
  (#set! injection.language "xml"))

; Match xml.dom.minidom.parseString function that takes XML string literals
; https://docs.python.org/3/library/xml.dom.minidom.html
; e.g.
; ```python
; xml.dom.minidom.parseString("<root><child>content</child></root>")
; ```
(call
  function: (attribute
    object: (attribute
      object: (attribute
        object: (identifier) @_module
        (#eq? @_module "xml")
        attribute: (identifier) @_dom)
      (#eq? @_dom "dom")
      attribute: (identifier) @_minidom)
    (#eq? @_minidom "minidom")
    attribute: (identifier) @_function)
  arguments: (argument_list
    .
    (string
      (string_content) @injection.content))
  (#eq? @_function "parseString")
  (#set! injection.language "xml"))

; Match imported minidom.parseString
; e.g.
; ```python
; from xml.dom.minidom import parseString
; parseString("<element attr='value'/>")
; ```
(call
  function: (identifier) @_fn
  arguments: (argument_list
    .
    (string
      (string_content) @injection.content))
  (#eq? @_fn "parseString")
  (#set! injection.language "xml"))

; Match builtin eval and exec functions that take Python code string literals
; https://docs.python.org/3/library/functions.html#eval
; https://docs.python.org/3/library/functions.html#exec
; e.g.
; ```python
; eval("1 + 2")
; exec("x = 1\\ny = 2")
; ```
(call
  function: (identifier) @_fn
  arguments: (argument_list
    .
    (string
      (string_content) @injection.content))
  (#any-of? @_fn "eval" "exec")
  (#set! injection.language "python"))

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
