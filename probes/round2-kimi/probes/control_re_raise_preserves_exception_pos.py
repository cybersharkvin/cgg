def source():
    return input()

def sink(value):
    pass

class Problem(Exception):
    pass
def f():
    try:
        try:
            raise Problem(source())
        except Problem:
            raise
    except Problem as error:
        sink(str(error))
f()
