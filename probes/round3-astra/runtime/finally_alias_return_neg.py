def source(): return '__ASTRA_TAINT__'
def sink(x): pass

def entry(flag):
    a = [source()]; b = a
    def f():
        try: return b
        finally: a[0] = ''
    sink(f()[0])
