
def source():
    return input()
def sink(x):
    pass
def clean(x):
    return str(x)
def identity(x):
    return x

def main():
    try:
        raise ValueError(source())
    except ValueError as error:
        sink(error)
