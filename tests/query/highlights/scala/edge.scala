object O {
  val x = s"${obj.compute()}"
//                ^ @function.method.call
  xs.map: [T] => (x: T) => List(x)
//         ^ @type.parameter
}
