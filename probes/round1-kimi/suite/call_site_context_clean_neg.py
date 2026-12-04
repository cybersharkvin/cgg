
def source():
    return input()
def sink(x):
    pass
def clean(x):
    return str(x)
def identity(x):
    return x

def relay(x):
    return x
def main():
    tainted = relay(source())
    clean_value = relay("")
    sink(clean_value)
