
def source():
    return input()
def sink(x):
    pass
def clean(x):
    return str(x)
def identity(x):
    return x

def target(first, second):
    sink(second)
def main():
    target(second=source(), first="")
