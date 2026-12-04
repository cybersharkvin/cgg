def source(): return '__ASTRA_TAINT__'
def sink(x): pass

def entry(flag):
    a = ['']; b = ['']; c = a
    if flag: c = b
    c = [source()]
    sink(a[0]); sink(b[0])
