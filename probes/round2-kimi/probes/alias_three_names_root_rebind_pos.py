def source():
    return input()

def sink(value):
    pass

def f():
    a = [source()]
    b = a
    c = b
    a = ['']
    sink(c[0])
f()
