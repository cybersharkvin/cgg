
def source():
    return input()
def sink(x):
    pass
def clean(x):
    return str(x)
def identity(x):
    return x

class Box:
    value = ""
def main():
    Box.value = source()
    b = Box()
    sink(b.value)
