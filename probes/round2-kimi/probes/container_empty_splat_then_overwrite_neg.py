def source():
    return input()

def sink(value):
    pass

def f():
    left = []
    right = [*left, source()]
    right[0] = ''
    sink(right[0])
f()
