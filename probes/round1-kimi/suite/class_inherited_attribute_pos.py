
def source():
    return input()
def sink(x):
    pass
def clean(x):
    return str(x)
def identity(x):
    return x

class Base:
    value = ""
class Child(Base):
    pass
def main():
    Base.value = source()
    sink(Child.value)
