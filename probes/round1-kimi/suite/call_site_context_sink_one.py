
def source():
    return input()
def sink(x):
    pass
def clean(x):
    return str(x)
def identity(x):
    return x

def check(x):
    sink(x)
def main():
    check(source())
    check("")
