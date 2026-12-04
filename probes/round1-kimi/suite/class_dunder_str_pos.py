
def source():
    return input()
def sink(x):
    pass
def clean(x):
    return str(x)
def identity(x):
    return x

class Box:
    def __init__(self, x):
        self.x = x
    def __str__(self):
        return self.x
def main():
    sink(str(Box(source())))
