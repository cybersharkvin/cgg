def source(): return '__ASTRA_TAINT__'
def sink(x): pass

def entry(flag):
    a = [source()]
    def f(x=a): return x[0]
    a = ['']
    sink(f())
