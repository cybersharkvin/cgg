def source(): return '__ASTRA_TAINT__'
def sink(x): pass

def entry(flag):
    a = ['']; b = a
    def f():
        try: return b
        finally: a[0] = source()
    sink(f()[0])
