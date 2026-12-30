enumview Sign {
  Positive
  Other
} for Int with sign(n) {
  if n > 0 {
    Positive
  } else {
    Other
  }
}

#custom.name([
  "a",
  "b",
])
fn run() -> Unit {
  print("ok")
}
