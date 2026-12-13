[
  "alpha"
  "beta"
  "dev"
  "pre"
  "rc"
] @keyword

(module_path) @string.special.path

(version) @string.special

((module_version) @punctuation.delimiter
  (#eq? @punctuation.delimiter "."))

(version
  major: (module_version) @constant.numeric
  minor: (module_version) @constant.numeric
  patch: (module_version) @constant.numeric)

[
  (number)
  (number_with_decimal)
  (hex_number)
] @constant.numeric

(hash_version) @attribute

(hash) @constant

(checksum
  "go.mod" @string)

[
  ":"
  "."
  "-"
  "/"
] @punctuation.delimiter
