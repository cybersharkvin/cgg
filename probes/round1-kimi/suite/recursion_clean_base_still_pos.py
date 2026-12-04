
def source():
    return input()
def sink(x):
    pass
def clean(x):
    return str(x)
def identity(x):
    return x

def rec(x, n):
    if n == 0:
        return ""
    if n == 1:
        return x
    return rec(x, n - 1)
def main():
    sink(rec(source(), 4))
