
def source():
    return input()
def sink(x):
    pass
def clean(x):
    return str(x)
def identity(x):
    return x

class Box:
    pass
def main():
    a = Box()
    b = a
    b.value = source()
    sink(a.value)
