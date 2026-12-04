def source():
    return input()

def sink(value):
    pass

class Box:
    value = ''
def f():
    Box.value = source()
    box = Box()
    box.value = ''
    del box.value
    sink(box.value)
f()
