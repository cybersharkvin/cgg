def source():
    return input()

def sink(value):
    pass

class Base:
    value = ''
class Child(Base):
    pass
def f():
    Base.value = source()
    sink(Child().value)
f()
