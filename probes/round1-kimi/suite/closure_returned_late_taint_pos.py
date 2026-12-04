
def source():
    return input()
def sink(x):
    pass
def clean(x):
    return str(x)
def identity(x):
    return x

def outer():
    x = ""
    def f():
        return x
    x = source()
    return f
def main():
    sink(outer()())
