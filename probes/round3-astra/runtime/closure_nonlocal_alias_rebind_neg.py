def source(): return '__ASTRA_TAINT__'
def sink(x): pass

def entry(flag):
    a = ['']; b = a
    def f():
        nonlocal a
        a = [source()]
    f()
    sink(b[0])
