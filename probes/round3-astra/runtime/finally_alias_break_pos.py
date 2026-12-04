def source(): return '__ASTRA_TAINT__'
def sink(x): pass

def entry(flag):
    a = ['']; b = a
    while True:
        try: break
        finally: b[0] = source()
    sink(a[0])
