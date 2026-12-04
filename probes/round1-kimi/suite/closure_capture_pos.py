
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
    def inner():
        return x
    sink(inner())
