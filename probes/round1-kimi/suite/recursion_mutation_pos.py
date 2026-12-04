
def source():
    return input()
def sink(x):
    pass
def clean(x):
    return str(x)
def identity(x):
    return x

def rec(box, n):
    if n == 0:
        box.value = source()
        return
    rec(box, n - 1)
class Box:
    pass
def main():
    box = Box()
    rec(box, 4)
    sink(box.value)
