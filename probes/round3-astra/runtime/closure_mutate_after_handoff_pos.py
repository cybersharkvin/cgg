def source(): return '__ASTRA_TAINT__'
def sink(x): pass

def apply(f, a, v):
    a[0] = v
    return f()
def entry(flag):
    a = ['']
    def f(): return a[0]
    sink(apply(f, a, source()))
