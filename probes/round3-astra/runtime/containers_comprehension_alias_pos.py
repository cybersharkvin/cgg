def source(): return '__ASTRA_TAINT__'
def sink(x): pass

def entry(flag):
    a = ['']; b = a
    [(b := [source()]) for i in [0]]
    sink(b[0])
