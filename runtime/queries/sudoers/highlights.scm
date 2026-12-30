; Comments
(comment) @comment

; Include directives (@include, @includedir, #include, #includedir)
(include_directive) @keyword.control.import

; Alias keywords
"User_Alias" @keyword

"Runas_Alias" @keyword

"Host_Alias" @keyword

"Cmnd_Alias" @keyword

; Defaults keyword
"Defaults" @keyword

; Special keywords
"ALL" @constant.builtin

"sudoedit" @function.builtin

; Tags (NOPASSWD:, PASSWD:, NOEXEC:, ...)
(tag) @attribute

; Alias names (uppercase identifiers)
(alias_name) @type

; Operators
(assignment_operator) @operator

"=" @operator

"!" @operator

":" @punctuation.delimiter

"," @punctuation.delimiter

"(" @punctuation.bracket

")" @punctuation.bracket

; Paths and commands
(path) @string.special.path

(command_path) @string.special.path

(directory) @string.special.path

(command_args) @string

; Strings
(quoted_string) @string

(escape_sequence) @constant.character.escape

; Defaults parameters
(parameter_name) @variable.other.member

(unquoted_value) @string

; User/host identifiers
(identifier) @variable

(group) @type.definition

(netgroup) @type.definition

(uid) @constant.numeric

; Network addresses
(ip_address) @constant.numeric

(ipv6_address) @constant.numeric

(network) @constant.numeric

(ipv6_network) @constant.numeric

; Command digests (sha256:...)
(digest_type) @keyword

(digest_value) @string.special

; Line continuation
(line_continuation) @punctuation.special
