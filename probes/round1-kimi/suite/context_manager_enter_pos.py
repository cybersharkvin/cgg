
def source():
    return input()
def sink(x):
    pass
def clean(x):
    return str(x)
def identity(x):
    return x

class Manager:
    def __enter__(self):
        return source()
    def __exit__(self, *args):
        pass
def main():
    with Manager() as x:
        sink(x)
