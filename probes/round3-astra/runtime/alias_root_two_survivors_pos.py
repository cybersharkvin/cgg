def source(): return '__ASTRA_TAINT__'
def sink(x): pass

def entry(flag):
    a = ['']; b = a; c = a
    a = ['']
    b[0] = source()
    sink(c[0])
