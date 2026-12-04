
def source():
    return input()
def sink(x):
    pass
def clean(x):
    return str(x)
def identity(x):
    return x

def main(flag):
    x = source()
    if flag:
        x = clean(x)
    else:
        x = clean(x)
    sink(x)
