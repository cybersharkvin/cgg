
def source():
    return input()
def sink(x):
    pass
def clean(x):
    return str(x)
def identity(x):
    return x

def main():
    xs = [source()]
    xs *= 2
    sink(xs[1])
