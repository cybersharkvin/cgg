
def source():
    return input()
def sink(x):
    pass
def clean(x):
    return str(x)
def identity(x):
    return x

def main():
    values = [source() for _ in range(2)]
    sink(values[0])
