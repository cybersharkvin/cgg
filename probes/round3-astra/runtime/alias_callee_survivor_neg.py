def source(): return '__ASTRA_TAINT__'
def sink(x): pass

def put(a):
    b = a
    a = ['']
    b[0] = ''
def entry(flag):
    a = [source()]
    put(a)
    sink(a[0])
