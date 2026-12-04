
def source():
    return input()
def sink(x):
    pass
def clean(x):
    return str(x)
def identity(x):
    return x

def main(xs):
    x = ""
    for _ in xs:
        sink(x)
        x = source()
