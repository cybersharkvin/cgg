
def source():
    return input()
def sink(x):
    pass
def clean(x):
    return str(x)
def identity(x):
    return x

def deco(arg):
    def apply(f):
        def wrapper(x):
            return f(x)
        return wrapper
    return apply
@deco("x")
def identity2(x):
    return x
def main():
    sink(identity2(source()))
