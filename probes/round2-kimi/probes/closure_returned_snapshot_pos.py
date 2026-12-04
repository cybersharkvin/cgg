def source():
    return input()

def sink(value):
    pass

def outer():
    x = source()
    return lambda: x
sink(outer()())
