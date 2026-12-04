def source():
    return input()

def sink(value):
    pass

def apply(fn):
    return fn()
def f():
    for x in [source()]:
        g = lambda: x
        sink(apply(g))
f()
