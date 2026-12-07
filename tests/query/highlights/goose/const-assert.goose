fn check<T>(value: linear T) {
//                 ^ @keyword
    const assert !holds_linear<T>, "expected a plain type";
//        ^ @keyword
    const assert = 1;
//        ^ @variable
}
