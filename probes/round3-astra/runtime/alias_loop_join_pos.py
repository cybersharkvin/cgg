def source(): return '__ASTRA_TAINT__'
def sink(x): pass

def entry(flag):
    a = ['']; b = ['']; c = a
    for i in [0]:
        if flag: c = b
        c[0] = source()
    sink(a[0]); sink(b[0])
