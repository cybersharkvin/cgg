
def source():
    return input()
def sink(x):
    pass
def clean(x):
    return str(x)
def identity(x):
    return x

def forward(**kwargs):
    return kwargs
def main():
    sink(forward(x=source())["x"])
