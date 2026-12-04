
def source():
    return input()
def sink(x):
    pass
def clean(x):
    return str(x)
def identity(x):
    return x

class C:
    @staticmethod
    def identity(x):
        return x
def main():
    sink(C.identity(source()))
