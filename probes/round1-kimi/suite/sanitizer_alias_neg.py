
def source():
    return input()
def sink(x):
    pass
def clean(x):
    return str(x)
def identity(x):
    return x

def main():
    sanitize = clean
    x = source()
    sink(sanitize(x))
