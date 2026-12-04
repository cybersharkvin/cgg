def source(): return '__ASTRA_TAINT__'
def sink(x): pass

def entry(flag): sink([source()] * 1)
