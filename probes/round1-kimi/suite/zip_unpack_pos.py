
def source():
    return input()
def sink(x):
    pass
def clean(x):
    return str(x)
def identity(x):
    return x

def main():
    for x, y in zip([source()], [""]):
        sink(x)
