
def source():
    return input()
def sink(x):
    pass
def clean(x):
    return str(x)
def identity(x):
    return x

def forward(*args):
    sink(args[1])
def main():
    forward("", source())
