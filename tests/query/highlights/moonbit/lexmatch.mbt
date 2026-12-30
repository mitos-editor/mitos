fn check(x : String) -> Unit {
  if x lexmatch? (host, ":" ("[0-9]+" as port_str)) {
//     ^ @keyword
//                ^ @variable
//                      ^ @string.regexp
//                           ^ @string.regexp
//                                       ^ @variable
    ignore("matched")
//         ^ @string
  }
}
