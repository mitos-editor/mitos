; `content` also aliases the bodies of sections, which have no delimiters, so
; anchor on the brackets to keep a section body from counting as a nesting level.
[
  (content
    "["
    "]")
  (group)
  (block)
  (math)
  (import
    "("
    ")")
  ; Parentheses of math calls, as in `f(x)` and `f(x, y)`, are direct children
  ; of the `apply` and `call` nodes, while code calls keep them in a `group`.
  ; Both delimiters are spelled out so the pattern matches each node only once.
  (call
    "("
    ")")
  (apply
    "("
    ")")
] @rainbow.scope

[
  "("
  ")"
  "["
  "]"
  "{"
  "}"
  "$"
] @rainbow.bracket

; Brackets nested in markup text, as in `a [b [c]] d`, are emitted as `text`
; tokens by the hidden `_brackets` rule, which makes them indistinguishable
; from regular text: only `content` nodes, as in `#table([a])`, are colored.
