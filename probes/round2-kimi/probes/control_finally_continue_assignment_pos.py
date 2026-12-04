def source():
    return input()

def sink(value):
    pass

def f():
    x = ''
    for _ in range(1):
        try:
            continue
        finally:
            x = source()
    sink(x)
f()
