def source():
    return input()

def sink(value):
    pass

def f():
    a = source()
    b = c = ''
    for _ in range(3):
        c = b
        b = a
    sink(c)
f()
