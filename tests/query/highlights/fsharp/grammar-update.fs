let result = try 1 with _ -> 2
//                 ^ @keyword.control.exception
let character = 'a'
//              ^ @constant.character
let formatted = $"{price:N2} {(price: float)}"
//                        ^ @string
//                                     ^ @type.builtin
