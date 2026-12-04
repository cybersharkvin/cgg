def source():
    return input()

def sink(value):
    pass

def f(items):
    values = {item: (y := source()) for item in items}
    sink(y)
f([1])
