def source():
    return input()

def sink(value):
    pass

def f():
    a = ['']
    b = a
    while True:
        try:
            break
        finally:
            b[0] = source()
    sink(a[0])
f()
