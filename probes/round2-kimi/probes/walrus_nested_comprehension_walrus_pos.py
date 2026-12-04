def source():
    return input()

def sink(value):
    pass

def f():
    values = [[(y := source()) for _ in range(1)] for _ in range(1)]
    sink(y)
f()
