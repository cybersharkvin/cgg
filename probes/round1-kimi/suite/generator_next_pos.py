
def source():
    return input()
def sink(x):
    pass
def clean(x):
    return str(x)
def identity(x):
    return x

def gen():
    yield source()
def main():
    sink(next(gen()))
