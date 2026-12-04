
def source():
    return input()
def sink(x):
    pass
def clean(x):
    return str(x)
def identity(x):
    return x

def outer():
    return lambda x: x
def main():
    sink(outer()(source()))
