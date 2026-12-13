app [main!] { pf: platform "https://example.com/p.tar.zst" }
#    ^ @special
#                                    ^ @string.special.url

import pf.Stdout exposing [line!]
#^ @keyword.control.import
#      ^ @namespace
#                ^ @keyword.control
#                          ^ @special

## Doc comment
#^ @comment.block.documentation

# A line comment
#^ @comment.line

greeting : Str -> Str
#^ @function.declaration
#          ^ @type.builtin
#              ^ @operator

greet = |name| Str.concat(name, "!")
#^ @function
#        ^ @variable.parameter
#              ^ @namespace
#                  ^ @function.method.call
#                         ^ @variable.parameter
#                               ^ @string

add = |a, b| a + b
#^ @function
#            ^ @variable.parameter
#               ^ @operator

sum = add(100, 5)
#     ^ @function.call

identity = |value| value
piped = 100 -> identity
#              ^ @function.call

when_demo = |n| match n {
#                ^ @keyword.control.conditional
#                      ^ @variable.parameter
    0 => "zero"
#   ^ @constant.numeric.integer
#        ^ @string
    _ => "many"
#   ^ @variable.builtin
}

color : [Red, Green, ..]
#        ^ @type.enum.variant

is_ok = |r| r == Ok(42)
#           ^ @variable.parameter
#             ^ @operator
#                ^ @constructor.call
#                   ^ @constant.numeric.integer

flag = Bool.True
#      ^ @namespace
#           ^ @constant.builtin.boolean

num = 0x2A
#     ^ @constant.numeric.integer

pi = 3.14
#    ^ @constant.numeric.float

esc = "a\u(0041)b"
#     ^ @string
#       ^ @constant.character.escape

expect 1 + 1 == 2
#^ @keyword.control
#        ^ @operator
