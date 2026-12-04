def source():
    return input()

def sink(value):
    pass

def f():
    x = source()
    for _ in range(1):
        try:
            continue
        finally:
            x = ''
    sink(x)
f()
