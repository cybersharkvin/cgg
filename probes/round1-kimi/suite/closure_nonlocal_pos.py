
def source():
    return input()
def sink(x):
    pass
def clean(x):
    return str(x)
def identity(x):
    return x

def outer():
    x = ""
    def set_value():
        nonlocal x
        x = source()
    def get_value():
        return x
    set_value()
    return get_value()
def main():
    sink(outer())
