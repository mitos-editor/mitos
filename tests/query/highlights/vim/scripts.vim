lua local count = 42
"   ^ @keyword
"         ^ @variable
py3 import vim
"   ^ @keyword.control.import
ruby puts 42
"    ^ @function.method.call
perl my $n = 42;
"    ^ @keyword.storage.modifier
python3 << END
import vim
#^ @keyword.control.import
END
echo "after"
"^ @keyword
"     ^ @string
lua << EOF_LUA
local value = 42
--    ^ @variable
EOF_LUA
