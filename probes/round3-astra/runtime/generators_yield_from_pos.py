def source(): return '__ASTRA_TAINT__'
def sink(x): pass

def child(x): yield x
def parent(x): yield from child(x)
def entry(flag):
    for x in parent(source()): sink(x)
