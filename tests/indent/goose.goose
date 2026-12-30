fn first(values: i32[:]) -> i32 {
    return values[
        0
    ];
}

fn second(values: i32[:]) -> i32 {
    let tail = values[
        1..
    ];
    return tail[0];
}
