def source():
    return input()

def sink(value):
    pass

def f(manager):
    with manager:
        return source()
sink(f(object()))
