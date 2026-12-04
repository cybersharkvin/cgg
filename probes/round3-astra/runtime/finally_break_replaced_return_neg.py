def source(): return '__ASTRA_TAINT__'
def sink(x): pass

def entry(flag):
    def f():
        while True:
            try: break
            finally: return ''
        return source()
    sink(f())
