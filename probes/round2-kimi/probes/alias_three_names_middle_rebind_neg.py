def source():
    return input()

def sink(value):
    pass

def f():
    a = ['']
    b = a
    c = b
    b = [source()]
    sink(c[0])
f()
