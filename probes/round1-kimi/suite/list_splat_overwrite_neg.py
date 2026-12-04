
def source():
    return input()
def sink(x):
    pass
def clean(x):
    return str(x)
def identity(x):
    return x

def main():
    left = [source()]
    right = [*left]
    right[0] = ""
    sink(right[0])
