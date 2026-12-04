
def source():
    return input()
def sink(x):
    pass
def clean(x):
    return str(x)
def identity(x):
    return x

def main():
    for i, x in enumerate([source()]):
        sink(x)
