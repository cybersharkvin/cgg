def source():
    return input()

def sink(value):
    pass

def f():
    x = source()
    def g(value=x):
        return value
    x = ''
    sink(g())
f()
