def source():
    return input()

def sink(value):
    pass

def f():
    left = [source(), '']
    right = ['', *left]
    right[1] = ''
    sink(right[1])
f()
