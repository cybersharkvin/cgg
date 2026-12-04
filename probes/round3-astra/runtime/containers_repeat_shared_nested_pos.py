def source(): return '__ASTRA_TAINT__'
def sink(x): pass

def entry(flag):
    a = [['']] * 2
    a[0][0] = source()
    sink(a[1][0])
