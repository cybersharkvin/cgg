def source():
    return input()

def sink(value):
    pass

def f():
    x = source()
    g = lambda value=x: value
    x = ''
    sink(g())
f()
