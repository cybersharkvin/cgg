def source():
    return input()

def sink(value):
    pass

def f():
    x = source()
    while True:
        try:
            break
        finally:
            x = ''
    sink(x)
f()
