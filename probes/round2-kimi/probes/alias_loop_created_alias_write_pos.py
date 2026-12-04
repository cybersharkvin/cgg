def source():
    return input()

def sink(value):
    pass

def f():
    a = ['']
    b = ['']
    for _ in range(1):
        b = a
    b[0] = source()
    sink(a[0])
f()
