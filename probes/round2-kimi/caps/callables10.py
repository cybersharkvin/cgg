def source():
    return input()

def sink(value):
    pass

def f0():
    return ''

def f1():
    return ''

def f2():
    return ''

def f3():
    return ''

def f4():
    return ''

def f5():
    return ''

def f6():
    return ''

def f7():
    return ''

def f8():
    return ''

def f9():
    return source()

def main(flag):
    f = f0
    if flag == 1:
        f = f1
    if flag == 2:
        f = f2
    if flag == 3:
        f = f3
    if flag == 4:
        f = f4
    if flag == 5:
        f = f5
    if flag == 6:
        f = f6
    if flag == 7:
        f = f7
    if flag == 8:
        f = f8
    if flag == 9:
        f = f9
    sink(f())
