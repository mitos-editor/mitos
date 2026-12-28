module example;
  initial begin
    get_item().value = 1;
//  ^ @function.call
//             ^ @variable.other.member
    array_at(0)[3] = 0;
//  ^ @function.call
  end
endmodule
