def source():
    return input()

def sink(value):
    pass

def f():
    while True:
        try:
            break
        finally:
            return
    sink(source())
f()
