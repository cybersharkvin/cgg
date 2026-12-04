
def source():
    return input()
def sink(x):
    pass
def clean(x):
    return str(x)
def identity(x):
    return x

class Base:
    def get(self):
        return ""
class Child(Base):
    def get(self):
        return source()
def main(b: Base):
    sink(b.get())
