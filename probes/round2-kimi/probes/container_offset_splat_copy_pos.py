def source():
    return input()

def sink(value):
    pass

def f():
    left = [source(), '']
    right = ['', *left]
    sink(right[1])
f()
