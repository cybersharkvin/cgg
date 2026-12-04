def source():
    return input()

def sink(value):
    pass

def f():
    xs = [source()]
    xs *= 2
    xs[0] = ''
    xs[1] = ''
    sink(xs[0])
f()
