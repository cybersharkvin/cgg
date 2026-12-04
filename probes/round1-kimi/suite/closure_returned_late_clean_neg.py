
def source():
    return input()
def sink(x):
    pass
def clean(x):
    return str(x)
def identity(x):
    return x

def outer():
    x = source()
    def f():
        return x
    x = ""
    return f
def main():
    sink(outer()())
