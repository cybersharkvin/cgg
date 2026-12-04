
def source():
    return input()
def sink(x):
    pass
def clean(x):
    return str(x)
def identity(x):
    return x

def main():
    values = [(y := source()) for _ in range(1)]
    sink(y)
