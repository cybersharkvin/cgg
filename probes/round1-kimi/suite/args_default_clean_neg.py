
def source():
    return input()
def sink(x):
    pass
def clean(x):
    return str(x)
def identity(x):
    return x

def target(x=""):
    sink(x)
def main():
    target()
