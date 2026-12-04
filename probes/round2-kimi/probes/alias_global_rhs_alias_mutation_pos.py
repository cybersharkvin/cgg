def source():
    return input()

def sink(value):
    pass

a = ['']
def f():
    global a
    b = a
    b[0] = source()
f()
sink(a[0])
