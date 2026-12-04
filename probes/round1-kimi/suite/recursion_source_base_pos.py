
def source():
    return input()
def sink(x):
    pass
def clean(x):
    return str(x)
def identity(x):
    return x

def rec(n):
    if n == 0:
        return source()
    return rec(n - 1)
def main():
    sink(rec(3))
