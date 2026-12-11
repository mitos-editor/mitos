fn sum(xs: []u32) u32 {
//     ^ @variable.parameter
    var total: u32 = 0;
//      ^ @variable
    for (xs) |item| {
//       ^ @variable.parameter
//            ^ @variable.parameter
        total += item;
//               ^ @variable.parameter
    }
}

fn main(init: std.process.Init) void {
//      ^ @variable.parameter
    var arena: std.heap.ArenaAllocator = .init(std.heap.page_allocator);
//                                        ^ @function.method.call
    const io = init.io;
//             ^ @variable.parameter
}
