; SPDX-License-Identifier: MIT
; Adapted from faldor20/tree-sitter-roc at 19cc6243c82b2f706810ea71fb8d89000b68b335.

([
  (line_comment)
  (doc_comment)
] @injection.content
  (#set! injection.language "comment"))
