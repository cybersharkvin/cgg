
def source():
    return input()
def sink(x):
    pass
def clean(x):
    return str(x)
def identity(x):
    return x

def target(first, *, second):
    sink(second)
def forward(*args, **kwargs):
    target(*args, **kwargs)
def main():
    forward("", second=source())
