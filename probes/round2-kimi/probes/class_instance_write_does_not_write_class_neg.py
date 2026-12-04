def source():
    return input()

def sink(value):
    pass

class Box:
    value = ''
def f():
    box = Box()
    box.value = source()
    sink(Box.value)
f()
