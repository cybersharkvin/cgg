def source():
    return input()

def sink(value):
    pass

def f0(): return ''
def f1(): return ''
def f2(): return ''
def f3(): return ''
def f4(): return source()
def f():
    unknown(f0, f1, f2, f3, f4)
    sink(source())
f()
