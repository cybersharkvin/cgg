def source():
    return input()

def sink(value):
    pass

class Problem(Exception):
    pass
def f():
    try:
        try:
            pass
        finally:
            raise Problem(source())
    except Problem as error:
        sink(str(error))
f()
