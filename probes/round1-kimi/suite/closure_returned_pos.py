
def source():
    return input()
def sink(x):
    pass
def clean(x):
    return str(x)
def identity(x):
    return x

def outer(x):
    def inner():
        return x
    return inner
def main():
    sink(outer(source())())
