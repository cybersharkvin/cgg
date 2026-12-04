def source(): return '__ASTRA_TAINT__'
def sink(x): pass

def entry(flag):
    a = [source()]; b = a; c = a
    a = ['']
    b[0] = ''
    sink(c[0])
