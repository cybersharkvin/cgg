def source():
    return input()

def sink(value):
    pass

class Base:
    value = ''
class Child(Base):
    value = ''
def f():
    Base.value = source()
    Child.value = ''
    sink(Child().value)
f()
