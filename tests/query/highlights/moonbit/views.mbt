using @pkg { Const as Alias }
//           ^ @constant
//                    ^ @constant

enumview Sign {
//^ @keyword.storage.type
//       ^ @type
  Positive
  Other
} for Int with sign(n) {
//             ^ @function.definition
  if n > 0 { Positive } else { Other }
}

fn example(bytes : Bytes) {
  var n = try! read()
//^ @keyword
//        ^ @keyword.control.exception
  let result = try? read()
//             ^ @keyword.control.exception
  proof_assert ∀ i : Int, i >= 0
//             ^ @operator
  proof_assert n > 0 → n >= 0
//                   ^ @operator
  match bytes {
    [u16le(x), ..] => x
//   ^ @constructor
    _ => n
  }
}
