def source():
    return input()

def sink(value):
    pass

def f():
    xs = [[source()]]
    xs *= 2
    sink(xs[1][0])
f()
