def source():
    return input()

def sink(value):
    pass

a = ['']
b = a
def f():
    global b
    b[0] = source()
f()
sink(a[0])
