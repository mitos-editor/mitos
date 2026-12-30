command! -nargs=1 Show echo <args>
"^ @keyword
"        ^ @variable.parameter
"                 ^ @function.macro
"                      ^ @string
Show hello
"^ @function.macro
nnoremap <silent> <F2> :Show hello<CR>
"        ^ @constant.builtin
"                 ^ @constant.character.escape
autocmd BufEnter *.vim ++once echo "hi"
"       ^ @constant
"                ^ @string.special
"                      ^ @keyword.storage.modifier
highlight Title guifg=#cc0000
"         ^ @type
"               ^ @variable.parameter
"                     ^ @constant
set foldexpr=MyFold(v:lnum) omnifunc=s:Complete
"            ^ @function.call
"                           ^ @variable.builtin
"                                      ^ @function.reference
set statusline=%{getcwd()}
"              ^ @punctuation.special
"                ^ @function.call
filetype plugin indent on
"        ^ @keyword.storage.modifier
silent! edit notes.txt
"^ @keyword.storage.modifier
"       ^ @keyword
"            ^ @string.special.path
