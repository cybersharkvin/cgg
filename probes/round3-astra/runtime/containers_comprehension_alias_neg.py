def source(): return '__ASTRA_TAINT__'
def sink(x): pass

def entry(flag):
    a = [source()]; b = a
    [(b := ['']) for i in [0]]
    sink(b[0])
