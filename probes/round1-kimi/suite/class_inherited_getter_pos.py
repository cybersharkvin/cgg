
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
        return self.value
class Child(Base):
    pass
def main():
    c = Child()
    c.value = source()
    sink(c.get())
