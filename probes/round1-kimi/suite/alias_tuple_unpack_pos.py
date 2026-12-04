
def source():
    return input()
def sink(x):
    pass
def clean(x):
    return str(x)
def identity(x):
    return x

def main():
    x = source()
    a, b = (x, "")
    sink(a)
