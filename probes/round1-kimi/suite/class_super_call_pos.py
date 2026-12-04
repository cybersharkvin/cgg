
def source():
    return input()
def sink(x):
    pass
def clean(x):
    return str(x)
def identity(x):
    return x

class Base:
    def identity(self, x):
        return x
class Child(Base):
    def identity(self, x):
        return super().identity(x)
def main():
    sink(Child().identity(source()))
