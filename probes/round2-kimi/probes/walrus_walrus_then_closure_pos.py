def source():
    return input()

def sink(value):
    pass

def f():
    x = ''
    values = [(x := source()) for _ in range(1)]
    g = lambda: x
    sink(g())
f()
