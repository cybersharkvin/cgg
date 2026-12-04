def source():
    return input()

def sink(value):
    pass

def f():
    a = source()
    b = c = d = ''
    for _ in range(4):
        d = c
        c = b
        b = a
    sink(d)
f()
