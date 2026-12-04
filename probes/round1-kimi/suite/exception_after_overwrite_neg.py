
def source():
    return input()
def sink(x):
    pass
def clean(x):
    return str(x)
def identity(x):
    return x

def main():
    x = ""
    try:
        x = source()
        raise ValueError()
    except ValueError:
        pass
    x = ""
    sink(x)
