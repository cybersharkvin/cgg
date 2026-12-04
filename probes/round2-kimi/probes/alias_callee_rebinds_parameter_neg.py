def source():
    return input()

def sink(value):
    pass

def mutate(items):
    items = ['']
    items[0] = source()
def f():
    a = ['']
    b = a
    mutate(b)
    sink(a[0])
f()
