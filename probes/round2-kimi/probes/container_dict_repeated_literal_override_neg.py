def source():
    return input()

def sink(value):
    pass

def f():
    left = {'x': ''}
    right = {**left, 'x': source(), 'x': ''}
    sink(right['x'])
f()
