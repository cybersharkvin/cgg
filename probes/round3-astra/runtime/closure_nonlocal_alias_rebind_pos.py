def source(): return '__ASTRA_TAINT__'
def sink(x): pass

def entry(flag):
    a = [source()]; b = a
    def f():
        nonlocal a
        a = ['']
    f()
    sink(b[0])
