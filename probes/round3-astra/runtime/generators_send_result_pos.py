def source(): return '__ASTRA_TAINT__'
def sink(x): pass

def values():
    x = yield ''
    yield x
def entry(flag):
    g = values(); next(g)
    sink(g.send(source()))
