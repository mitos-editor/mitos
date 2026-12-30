{
  text = import "a.txt" as 'Text,
#                       ^ @keyword.control.import
  pkg = import my_package,
#              ^ @namespace
}
