
def source():
    return input()
def sink(x):
    pass
def clean(x):
    return str(x)
def identity(x):
    return x

def main():
    d = {"x": source()}
    for key, value in d.items():
        sink(value)
