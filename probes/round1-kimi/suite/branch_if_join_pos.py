
def source():
    return input()
def sink(x):
    pass
def clean(x):
    return str(x)
def identity(x):
    return x

def main(flag):
    if flag:
        x = source()
    else:
        x = ""
    sink(x)
