const std = @import("std");
//          ^ @keyword.control.import
pub fn main(init: std.process.Init) void {
    obj.doThing();
//      ^ @function.method.call
    helper(x);
//  ^ @function.call
    const y = obj.field;
//                ^ @variable.other.member
    var arena: std.heap.ArenaAllocator = .init(std.heap.page_allocator);
//                                        ^ @function.method.call
    var atomic = std.atomic.Value(u32).init(0);
//                                     ^ @function.method.call
}
