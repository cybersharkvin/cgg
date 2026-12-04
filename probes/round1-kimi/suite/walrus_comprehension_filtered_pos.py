
def source():
    return input()
def sink(x):
    pass
def clean(x):
    return str(x)
def identity(x):
    return x

def main(xs):
    values = [y for x in xs if (y := source())]
    sink(values[0])
