def source(): return '__ASTRA_TAINT__'
def sink(x): pass

def entry(flag):
    a = [source()]; b = a
    for i in [0]:
        try:
            try: continue
            finally: b[0] = source()
        finally: a[0] = ''
    sink(b[0])
