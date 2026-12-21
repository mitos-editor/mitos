#!/usr/bin/env dotnet
//^ @keyword.directive
#:package Example@1.2.3
//^ @keyword.directive
//        ^ @variable
//               ^ @punctuation.delimiter
//                ^ @string
#define DEBUG
//^ @keyword.directive
#if DEBUG
//^ @keyword.directive
class Enabled {}
//    ^ @type
#else
class Disabled {}
//    ^ @comment
#endif
//^ @keyword.directive
