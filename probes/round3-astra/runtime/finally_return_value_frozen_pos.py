def source(): return '__ASTRA_TAINT__'
def sink(x): pass

def entry(flag):
    x = source()
    def f():
        nonlocal x
        try: return x
        finally: x = ''
    sink(f())
