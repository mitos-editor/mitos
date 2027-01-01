popen("echo test", "r")
#      ^ @function.builtin
#                   ^ @string
subprocess.run(args, input="echo test")
#                           ^ @string
xml.etree.ElementTree.fromstring("<root/>")
#                                  ^ @tag
ET.XML("<root/>")
#        ^ @tag
numpy.fromstring("<root/>")
#                  ^ @string
xml.dom.minidom.parseString("<root/>")
#                             ^ @tag
json.loads('{"key":42}')
#                  ^ @constant.numeric
eval("True")
#     ^ @constant.builtin.boolean
