
def source():
    return input()
def sink(x):
    pass
def clean(x):
    return str(x)
def identity(x):
    return x

def forward(*args):
    for arg in args:
        sink(arg)
def main():
    forward(source())
