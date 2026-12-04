def source(): return '__ASTRA_TAINT__'
def sink(x): pass

def apply(setter, get):
    setter()
    return get()
def entry(flag):
    x = ''
    def setter():
        nonlocal x
        x = source()
    def get(): return x
    sink(apply(setter, get))
