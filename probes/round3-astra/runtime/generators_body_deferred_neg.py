def source(): return '__ASTRA_TAINT__'
def sink(x): pass

def gen():
    sink(source())
    yield ''
def entry(flag):
    g = gen()
    g.close()
