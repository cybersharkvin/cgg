def source(): return '__ASTRA_TAINT__'
def sink(x): pass

def entry(flag):
    a = ['']
    f = lambda x=a: x[0]
    a[0] = source()
    sink(f())
