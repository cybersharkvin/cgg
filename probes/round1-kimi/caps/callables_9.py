def f0(): return ""
def f1(): return ""
def f2(): return ""
def f3(): return ""
def f4(): return ""
def f5(): return ""
def f6(): return ""
def f7(): return ""
def f8(): return source()
def source(): return input()
def sink(x): pass
def main(selector):
    if selector == 0:
        f = f0
    elif selector == 1:
        f = f1
    elif selector == 2:
        f = f2
    elif selector == 3:
        f = f3
    elif selector == 4:
        f = f4
    elif selector == 5:
        f = f5
    elif selector == 6:
        f = f6
    elif selector == 7:
        f = f7
    elif selector == 8:
        f = f8
    else:
        f = f0
    sink(f())
