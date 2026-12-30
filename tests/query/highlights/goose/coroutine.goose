coro fn serve() -> i64 yield i64 resume i64 {
//^ @keyword.storage.modifier
//                     ^ @keyword.control
//                               ^ @keyword.control
    yield 1;
//  ^ @keyword.control.return
    return 0;
}
