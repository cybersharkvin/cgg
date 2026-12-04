
def source():
    return input()
def sink(x):
    pass
def clean(x):
    return str(x)
def identity(x):
    return x

def rec(x, n):
    return x if n == 0 else rec(x, n - 1) + ""
def main():
    sink(rec(source(), 20))
