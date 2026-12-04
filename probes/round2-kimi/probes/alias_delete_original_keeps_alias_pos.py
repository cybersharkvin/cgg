def source():
    return input()

def sink(value):
    pass

def f():
    a = [source()]
    b = a
    del a
    sink(b[0])
f()
