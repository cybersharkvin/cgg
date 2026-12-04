def source():
    return input()

def sink(value):
    pass

class Problem(Exception):
    pass
def f():
    try:
        raise ValueError(source()) from Problem()
    except ValueError as error:
        sink(str(error))
f()
