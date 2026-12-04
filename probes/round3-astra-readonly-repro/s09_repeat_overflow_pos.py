def source():
    return input()

def sink(v):
    pass

def f():
    xs = [source(), ""]
    xs *= 9223372036854775808
    sink(xs)
