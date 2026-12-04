
def source():
    return input()
def sink(x):
    pass
def clean(x):
    return str(x)
def identity(x):
    return x

def main():
    xs = [""]
    xs.insert(0, source())
    sink(xs[0])
