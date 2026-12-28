Requires: libfoo >= 1:2.3-4
#         ^ @namespace
#                   ^ @constant.numeric.float
Requires: lib%{name} = %(echo 42)
#         ^ @namespace
#              ^ @function.macro
#                      ^ @punctuation.special
#                        ^ @string
