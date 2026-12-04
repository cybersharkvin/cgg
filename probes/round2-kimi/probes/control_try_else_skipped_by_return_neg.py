def source():
    return input()

def sink(value):
    pass

def f():
    try:
        return
    except ValueError:
        pass
    else:
        sink(source())
f()
