
def source():
    return input()
def sink(x):
    pass
def clean(x):
    return str(x)
def identity(x):
    return x

def main():
    first, *rest = [1, source(), 3]
    sink(rest[0])
