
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
    right = [*left, ""]
    sink(right[0])
