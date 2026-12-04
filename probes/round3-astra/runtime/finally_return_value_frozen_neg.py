def source(): return '__ASTRA_TAINT__'
def sink(x): pass

def entry(flag):
    x = ''
    def f():
        nonlocal x
        try: return x
        finally: x = source()
    sink(f())
