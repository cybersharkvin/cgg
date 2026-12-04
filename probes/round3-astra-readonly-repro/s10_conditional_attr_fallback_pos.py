def source():
    return input()

def sink(v):
    pass

class Box:
    pass

def f(flag):
    Box.value = source()
    box = Box()
    if flag:
        box.value = ""
    sink(box.value)
