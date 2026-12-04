
def source():
    return input()
def sink(x):
    pass
def clean(x):
    return str(x)
def identity(x):
    return x

def mutate(a):
    a[0] = source()
def main():
    original = [""]
    mutate(original)
    sink(original[0])
