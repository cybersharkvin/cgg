def source():
    return input()

def sink(value):
    pass

def f():
    a = ['']
    b = a
    c = b
    c[0] = source()
    sink(a[0])
f()
