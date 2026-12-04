def source(): return '__ASTRA_TAINT__'
def sink(x): pass

def entry(flag):
    a = [[source()]] * 2
    a[0][0] = ''
    sink(a[1][0])
