
def source():
    return input()
def sink(x):
    pass
def clean(x):
    return str(x)
def identity(x):
    return x

def main():
    a = [source()]
    b = a
    b[0] = ""
    sink(a[0])
