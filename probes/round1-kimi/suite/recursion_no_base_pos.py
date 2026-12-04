
def source():
    return input()
def sink(x):
    pass
def clean(x):
    return str(x)
def identity(x):
    return x

def rec(x):
    sink(x)
    return rec(x)
def main():
    rec(source())
