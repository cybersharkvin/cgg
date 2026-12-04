def source():
    return input()

def sink(v):
    pass

class Problem(Exception):
    pass

def f():
    try:
        try:
            raise Problem(source())
        finally:
            raise
    except Problem as e:
        sink(str(e))
