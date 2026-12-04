
def source():
    return input()
def sink(x):
    pass
def clean(x):
    return str(x)
def identity(x):
    return x

def main():
    d = {source(): "safe"}
    for key in d.keys():
        sink(key)
