def source(): return '__ASTRA_TAINT__'
def sink(x): pass

def put(a):
    b = a
    a = ['']
    b[0] = source()
def entry(flag):
    a = ['']
    put(a)
    sink(a[0])
