def source():
    return input()

def sink(value):
    pass

def f(items):
    values = [item for item in items if (y := source())]
    sink(y)
f([1])
