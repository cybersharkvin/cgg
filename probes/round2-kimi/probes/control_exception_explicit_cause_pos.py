def source():
    return input()

def sink(value):
    pass

class Problem(Exception):
    pass
def f():
    try:
        raise ValueError() from Problem(source())
    except ValueError as error:
        sink(error.__cause__)
f()
