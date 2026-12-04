def source():
    return input()

def sink(value):
    pass

def f():
    left = {'x': {'deep': source()}}
    right = {**left, 'x': {}}
    sink(right['x']['deep'])
f()
