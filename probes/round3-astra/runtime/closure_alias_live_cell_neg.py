def source(): return '__ASTRA_TAINT__'
def sink(x): pass

def apply(f): return f()
def entry(flag):
    a = [source()]; b = a
    def f(): return b[0]
    a[0] = ''
    sink(apply(f))
