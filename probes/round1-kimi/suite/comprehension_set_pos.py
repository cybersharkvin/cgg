
def source():
    return input()
def sink(x):
    pass
def clean(x):
    return str(x)
def identity(x):
    return x

def main():
    values = {x for x in [source()]}
    sink(values.pop())
