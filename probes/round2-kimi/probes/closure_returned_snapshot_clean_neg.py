def source():
    return input()

def sink(value):
    pass

def outer():
    x = source()
    g = lambda: x
    x = ''
    return g
sink(outer()())
