def source():
    return input()

def sink(value):
    pass

def f(flag):
    a = ['']
    if flag:
        b = a
    else:
        b = ['']
    b[0] = source()
    sink(a[0])
f(True)
