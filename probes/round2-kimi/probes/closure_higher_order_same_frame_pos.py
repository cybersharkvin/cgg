def source():
    return input()

def sink(value):
    pass

def apply(fn):
    return fn()
def f():
    x = ''
    g = lambda: x
    x = source()
    sink(apply(g))
f()
