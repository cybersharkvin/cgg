def source(): return '__ASTRA_TAINT__'
def sink(x): pass

def entry(flag):
    a = ['']
    def f(x=a): return x[0]
    a = [source()]
    sink(f())
