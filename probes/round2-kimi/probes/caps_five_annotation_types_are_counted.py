def source():
    return input()

def sink(value):
    pass

class A: pass
class B: pass
class C: pass
class D: pass
class E: pass
def f(value: A | B | C | D | E):
    sink(source())
f(A())
