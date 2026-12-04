def source():
    return input()

def sink(value):
    pass

def f():
    x = ''
    g = lambda: x
    for x in [source()]:
        pass
    sink(g())
f()
