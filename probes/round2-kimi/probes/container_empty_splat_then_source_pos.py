def source():
    return input()

def sink(value):
    pass

def f():
    left = []
    right = [*left, source()]
    sink(right[0])
f()
