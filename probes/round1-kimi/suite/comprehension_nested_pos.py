
def source():
    return input()
def sink(x):
    pass
def clean(x):
    return str(x)
def identity(x):
    return x

def main():
    values = [y for x in [[source()]] for y in x]
    sink(values[0])
