def source():
    return input()

def sink(value):
    pass

def outer():
    a = ['']
    b = a
    def inner():
        nonlocal b
        b[0] = source()
    inner()
    sink(a[0])
outer()
