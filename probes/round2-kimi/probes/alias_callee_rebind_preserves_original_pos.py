def source():
    return input()

def sink(value):
    pass

def mutate(items):
    items = ['']
    items[0] = ''
def f():
    a = [source()]
    b = a
    mutate(b)
    sink(a[0])
f()
