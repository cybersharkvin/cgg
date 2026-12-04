
def source():
    return input()
def sink(x):
    pass
def clean(x):
    return str(x)
def identity(x):
    return x

def main():
    a = {"x": ""}
    b = a
    b["x"] = source()
    sink(a["x"])
