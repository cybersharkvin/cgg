def source():
    return input()

def sink(v):
    pass

def f():
    a = [""]
    b = a
    c = a
    a = [""]
    b[0] = source()
    sink(c[0])
