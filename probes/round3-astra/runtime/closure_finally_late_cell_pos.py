def source(): return '__ASTRA_TAINT__'
def sink(x): pass

def apply(f): return f()
def entry(flag):
    x = ''
    def f(): return x
    try: pass
    finally: x = source()
    sink(apply(f))
