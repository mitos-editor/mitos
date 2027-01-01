((comment) @injection.content
  (#set! injection.language "comment"))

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

; https://docs.python.org/3/library/sqlite3.html
; https://docs.python.org/3/library/sqlite3.html#module-functions
; Module functions that take SQL string literals
; e.g.
; ```python
; from sqlite3 import complete_statement
; complete_statement("SELECT foo FROM bar;")
; ```
(call
  function: (identifier) @_fn
  arguments: (argument_list
    .
    (string
      (string_content) @injection.content))
  (#any-of? @_fn "complete_statement")
  (#set! injection.language "sql"))

; e.g.
; ```python
; sqlite3.complete_statement("SELECT foo FROM bar;")
; ```
(call
  function: (attribute
    object: (identifier) @_mod
    attribute: (identifier) @_fn)
  arguments: (argument_list
    .
    (string
      (string_content) @injection.content))
  (#eq? @_mod "sqlite3")
  (#any-of? @_fn "complete_statement")
  (#set! injection.language "sql"))

; Connection and Cursor methods that take SQL string literals
; e.g.
; ```python
; con.execute("CREATE TABLE test(col);")
; con.executemany("INSERT INTO test VALUES(?);", data)
; con.executescript("BEGIN; CREATE TABLE test(col); COMMIT;")
; cur.execute("SELECT * FROM test;")
; cur.executemany("INSERT INTO test VALUES(?);", data)
; cur.executescript("BEGIN; CREATE TABLE test(col); COMMIT;")
; ```
(call
  function: (attribute
    attribute: (identifier) @_fn)
  arguments: (argument_list
    .
    (string
      (string_content) @injection.content))
  (#any-of? @_fn "execute" "executemany" "executescript")
  (#set! injection.language "sql"))
