def source():
    return input()

def sink(value):
    pass

def f():
    a = ['']
    b = a
    try:
        pass
    finally:
        b[0] = source()
    sink(a[0])
f()
