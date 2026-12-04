def source(): return '__ASTRA_TAINT__'
def sink(x): pass

def entry(flag):
    a = [source()]; b = [source()]; c = a
    if flag: c = b
    c = ['']
    sink(a[0]); sink(b[0])
