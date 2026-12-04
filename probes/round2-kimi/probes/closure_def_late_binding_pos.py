def source():
    return input()

def sink(value):
    pass

def f():
    x = ''
    def g():
        return x
    x = source()
    sink(g())
f()
