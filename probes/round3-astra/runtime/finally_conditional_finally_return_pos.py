def source(): return '__ASTRA_TAINT__'
def sink(x): pass

def entry(flag):
    def f():
        try: return source()
        finally:
            if flag: return source()
    sink(f())
