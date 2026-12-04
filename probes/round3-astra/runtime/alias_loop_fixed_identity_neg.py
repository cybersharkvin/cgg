def source(): return '__ASTRA_TAINT__'
def sink(x): pass

def entry(flag):
    a = [source()]; b = a
    for i in [0, 1]:
        a = ['']
        b[0] = ''
    sink(b[0])
