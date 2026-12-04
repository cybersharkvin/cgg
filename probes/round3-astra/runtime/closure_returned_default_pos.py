def source(): return '__ASTRA_TAINT__'
def sink(x): pass

def make(x):
    def get(v=x): return v
    return get
def entry(flag):
    g = make(source())
    sink(g())
