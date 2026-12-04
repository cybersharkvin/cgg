def source(): return '__ASTRA_TAINT__'
def sink(x): pass

def make():
    x = ''
    try: return lambda: x
    finally: x = source()
def entry(flag):
    g = make()
    sink(g())
