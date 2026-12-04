def source():
    return input()

def sink(v):
    pass

def f():
    sink(*{0: source()})

def g():
    sink(*{source(): 1})
