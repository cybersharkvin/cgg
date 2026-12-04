def source():
    return input()

def sink(value):
    pass

def f():
    a = ['']
    b = a
    del b
    b = [source()]
    sink(a[0])
f()
