def source(): return '__ASTRA_TAINT__'
def sink(x): pass

def make():
    x = source()
    try: return lambda: x
    finally: x = ''
def entry(flag):
    g = make()
    sink(g())
