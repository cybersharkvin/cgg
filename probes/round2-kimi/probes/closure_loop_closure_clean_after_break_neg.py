def source():
    return input()

def sink(value):
    pass

def f():
    x = source()
    g = lambda: x
    while True:
        x = ''
        break
    sink(g())
f()
