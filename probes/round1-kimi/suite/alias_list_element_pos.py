
def source():
    return input()
def sink(x):
    pass
def clean(x):
    return str(x)
def identity(x):
    return x

def main():
    a = [""]
    b = a
    b[0] = source()
    sink(a[0])
