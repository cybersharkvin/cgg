def source(): return '__ASTRA_TAINT__'
def sink(x): pass

def entry(flag):
    a = ['']; b = a
    def f(x=b): return x[0]
    a[0] = source()
    sink(f())
