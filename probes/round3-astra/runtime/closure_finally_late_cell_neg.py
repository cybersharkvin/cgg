def source(): return '__ASTRA_TAINT__'
def sink(x): pass

def apply(f): return f()
def entry(flag):
    x = source()
    def f(): return x
    try: pass
    finally: x = ''
    sink(apply(f))
