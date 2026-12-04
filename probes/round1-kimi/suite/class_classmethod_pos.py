
def source():
    return input()
def sink(x):
    pass
def clean(x):
    return str(x)
def identity(x):
    return x

class C:
    @classmethod
    def identity(cls, x):
        return x
def main():
    sink(C.identity(source()))
