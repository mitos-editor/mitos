app [main!] { pf: platform "./platform/main.roc" }

import pf.Stdout

main! = || {
    Stdout.line!("Hello, world!")
    x = 1 + 2
    x
}

greet = |name| {
    greeting = Str.concat(name, "!")
    greeting
}

add = |
    left,
    right,
| left + right

when_demo = |n| {
    match n {
        0 => "zero"
        _ => "many"
    }
}

if_demo = |n|
    if n == 1
        "one"
    else if n == 2
        "two"
    else
        "many"

list_demo = [
    1,
    2,
    3,
]

record_demo = {
    x: 1,
    y: 2,
}

for_demo = |nums| {
    var $sum = 0
    for n in nums {
        $sum = $sum + n
    }
    $sum
}

expect 1 + 1 == 2

Animal := [Dog(Str), Cat(Str)].{
    is_eq = |a, b| a == b
}

Kind : [
    LineTooLong(U64),
    MissingConformance,
    MissingDocComment(Str),
    MissingExpectComment,
    MissingImplementationTest(Str),
    MissingModuleComment,
    NumericAsciiByteComparison,
    StaleDocGap(Str),
    StaticLiteralJoin,
]

Point : {
    x : U64,
    y : U64,
}

concat_demo =
    Str.concat(
        "hello, ",
        "world",
    )

tag_payload = |k|
    match k {
        LineTooLong(size) =>
            size
        _ => 0
    }

bytes_index = |bytes, index|
    if index >= bytes.len() {
        index
    } else {
        byte = Tidy.byte_at(bytes, index)
        if Tidy.is_whitespace(byte) {
            Tidy.skip_trivia(bytes, index + 1)
        } else if byte == '#' {
            Tidy.skip_trivia(bytes, Tidy.skip_comment(bytes, index))
        } else {
            index
        }
    }

bare_block = ||
    {
        x = 1
        x
    }
