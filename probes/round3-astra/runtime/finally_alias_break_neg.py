def source(): return '__ASTRA_TAINT__'
def sink(x): pass

def entry(flag):
    a = [source()]; b = a
    while True:
        try: break
        finally: b[0] = ''
    sink(a[0])
