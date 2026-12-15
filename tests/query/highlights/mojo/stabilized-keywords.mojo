enum Color:
#^ @keyword
    case red

union Option:
#^ @keyword
    case empty

def check(ok: Bool):
    guard ok else:
#   ^ @keyword.control.conditional
        return
