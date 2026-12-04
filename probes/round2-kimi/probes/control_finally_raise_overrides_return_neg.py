def source():
    return input()

def sink(value):
    pass

def f():
    try:
        return source()
    finally:
        raise ValueError()
try:
    sink(f())
except ValueError:
    pass
