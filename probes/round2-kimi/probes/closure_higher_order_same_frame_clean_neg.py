def source():
    return input()

def sink(value):
    pass

def apply(fn):
    return fn()
def f():
    x = source()
    g = lambda: x
    x = ''
    sink(apply(g))
f()
