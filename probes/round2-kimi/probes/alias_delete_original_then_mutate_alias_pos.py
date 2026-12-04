def source():
    return input()

def sink(value):
    pass

def f():
    a = ['']
    b = a
    del a
    b[0] = source()
    sink(b[0])
f()
