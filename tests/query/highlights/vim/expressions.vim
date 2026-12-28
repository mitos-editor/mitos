function! s:Read(value = fallback) abort
"           ^ @function.definition
"                ^ @variable.parameter
"                        ^ @variable
  return $"result {a:value ?? 0}"
" ^ @keyword.control.return
"          ^ @string
"                 ^ @punctuation.special
"                          ^ @operator
endfunction
let data = #{key: 0z1234}
"            ^ @variable.other.member
"                 ^ @constant.numeric
if data.key ==# 'yes'
"           ^ @operator
  call data.Read()
"           ^ @function.method.call
endif
