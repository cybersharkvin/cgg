def source():
    return input()

def sink(value):
    pass

def f():
    x = ''
    while True:
        try:
            break
        finally:
            x = source()
    sink(x)
f()
