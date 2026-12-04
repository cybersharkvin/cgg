def source():
    return input()

def sink(v):
    pass

def f():
    sink(*{9223372036854775807: source()})
