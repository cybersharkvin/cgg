def source():
    return input()

def sink(value):
    pass

a = ['']
b = a
def f():
    global b
    b = [source()]
f()
sink(a[0])
