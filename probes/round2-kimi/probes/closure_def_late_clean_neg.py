def source():
    return input()

def sink(value):
    pass

def f():
    x = source()
    def g():
        return x
    x = ''
    sink(g())
f()
