def source():
    return input()

def sink(value):
    pass

def outer():
    a = ['']
    b = a
    def inner():
        nonlocal b
        b = [source()]
    inner()
    sink(a[0])
outer()
