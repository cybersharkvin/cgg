def source():
    return input()

def sink(value):
    pass

def outer():
    a = ['']
    def inner():
        nonlocal a
        b = a
        b[0] = source()
    inner()
    sink(a[0])
outer()
