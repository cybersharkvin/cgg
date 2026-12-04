def source():
    return input()

def sink(value):
    pass

def f():
    xs = ['']
    count = source()
    xs *= count
    sink(xs[0])
f()
