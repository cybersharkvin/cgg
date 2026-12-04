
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
    f = lambda: x
    x = ""
    sink(f())
