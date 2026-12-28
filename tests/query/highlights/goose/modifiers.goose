pure fn square(n: i64) -> i64 requires n >= 0 { n * n }
//^ @keyword.storage.modifier
//                            ^ @keyword.storage.modifier

fn sum(xs: distinct f32[:]) -> f32 {
//         ^ @keyword.storage.modifier
    reduce var total = 0.0;
//  ^ @keyword
    par simd for x in xs { total += x; }
//  ^ @keyword.control.repeat
//      ^ @keyword.storage.modifier
    return total;
}

fn names(par: i64, reduce: i64) {}
//       ^ @variable.parameter
//                 ^ @variable.parameter
