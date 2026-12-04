
def source():
    return input()
def sink(x):
    pass
def clean(x):
    return str(x)
def identity(x):
    return x

def main():
    values = [source()]
    sink(", ".join(f"{x}" for x in values))
