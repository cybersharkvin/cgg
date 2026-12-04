def source():
    return input()

def sink(value):
    pass

def f():
    a = ['']
    y = a
    values = [(y := ['']) for _ in range(1)]
    y[0] = source()
    sink(a[0])
f()
