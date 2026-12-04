
def source():
    return input()
def sink(x):
    pass
def clean(x):
    return str(x)
def identity(x):
    return x

def forward(*args):
    return args
def main():
    sink(forward(source())[0])
